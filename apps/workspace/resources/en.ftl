# AzWorkspace's words in English (src/l10n.rs). Every key the source names is here and in de.ftl.

## The window
azworkspace-title = Azlin Workspace
azworkspace-wizard-title = Azlin Workspace Setup
azworkspace-about-title = About Azlin Workspace
azworkspace-about-summary = Installs the Azlin apps and keeps them up to date.
azworkspace-version = Version
azworkspace-yes = Yes
azworkspace-no = No
azworkspace-shortcuts = Azlin Workspace
azworkspace-shortcut-about = About Azlin Workspace
azworkspace-shortcut-check = Check for updates
azworkspace-shortcut-escape = Close open box

## The frame of the flows
azworkspace-flow-step = Step { $step } of { $steps }
azworkspace-flow-place = { $step }: { $name }
azworkspace-flow-back = Back
azworkspace-flow-continue = Continue
azworkspace-ask-flow-title = Discard entries?
azworkspace-ask-flow = What you entered here is deleted.
azworkspace-ask-flow-go = Discard
azworkspace-ask-mail-title = Switch email to your server?
azworkspace-ask-mail = New emails to { $domain } go to { $company } today. From now on they arrive on your server. Everyone needs a mailbox there first. Emails that are already at { $company } stay there.
azworkspace-ask-mail-other = If email for { $domain } is already set up somewhere else, new emails arrive on your server from now on. Everyone needs a mailbox there first.
azworkspace-ask-mail-go = Switch
azworkspace-mail-today = New emails to { $domain } go to { $company } today, until the MX record is replaced.

## The wizard's steps
azworkspace-step-welcome = Welcome
azworkspace-step-package-manager = Package manager
azworkspace-step-destination = Destination
azworkspace-step-components = Apps
azworkspace-step-channel = Updates
azworkspace-step-ready = Ready to install
azworkspace-step-installing = Installing
azworkspace-step-finish = Done
azworkspace-button-next = Next
azworkspace-button-install = Install
azworkspace-button-finish = Finish
azworkspace-button-cancel = Cancel

## The wizard's pages
azworkspace-welcome-title = Install Azlin apps
azworkspace-welcome-text = Installs the apps you pick into a folder of your own.
azworkspace-welcome-signed = Every app is checked against its signature.
azworkspace-welcome-unsigned = Test build: apps are checked against their checksum only.
azworkspace-welcome-unavailable = This build has no update signing key. It cannot fetch or install apps.
azworkspace-pm-found = { $manager } can install the Azlin apps and keep them up to date.
azworkspace-pm-root = { $manager } needs administrator rights. Setup installs into your home folder instead. To use { $manager }, run the command below.
azworkspace-pm-how = To install through { $manager }, run this in a terminal:
azworkspace-copy = Copy
azworkspace-copied = The command is on the clipboard.
azworkspace-pm-choose-manager = Install with { $manager } (recommended)
azworkspace-pm-choose-azlin = Install in home folder
azworkspace-pm-runs = Runs this command and shows its output. { $manager } may ask for your password.
azworkspace-ready-command = Command
azworkspace-ready-no-apps = Pick at least one app.
azworkspace-installing-through = Installing through { $manager }...
azworkspace-component-runtime = Azlin runtime
azworkspace-group-office = Office
azworkspace-group-communication = Mail, calendar and contacts
azworkspace-group-media = Pictures, music and video
azworkspace-group-tools = Tools
azworkspace-channel-stable = Stable
azworkspace-channel-beta = Beta
azworkspace-autoupdate = Keep apps up to date automatically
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
azworkspace-finish-title = Azlin apps installed
azworkspace-finish-text = The Azlin apps are installed.
azworkspace-finish-show-apps = Show installed apps

## The apps
azworkspace-app-runtime = The library every Azlin app runs on.
azworkspace-app-azwriter = Documents on A4 pages, kept as Markdown files
azworkspace-app-azsheets = Spreadsheets with formulas and charts
azworkspace-app-azshow = Presentations and the presenter view
azworkspace-app-aznotes = Notes in notebooks, with tags
azworkspace-app-azpdf = Read and search PDF files
azworkspace-app-azreader = Read e-books
azworkspace-app-azreview = Review code with a pen
azworkspace-app-azcompanion = Your phone as a touchpad for AzReview
azworkspace-app-azbuilder = Design Azul interfaces
azworkspace-app-azmail = Mail from your accounts, kept as files
azworkspace-app-azcalendar = Calendars and meetings
azworkspace-app-azcontacts = Address book
azworkspace-app-aztasks = To-dos and reminders
azworkspace-app-azmeet = Video meetings
azworkspace-app-azchat = Chat with your team
azworkspace-app-aznews = News from the feeds you follow
azworkspace-app-azphoto = Edit photos
azworkspace-app-azpaint = Paint and draw
azworkspace-app-azmusic = Music library
azworkspace-app-azplayer = Watch videos
azworkspace-app-azvideocut = Cut videos
azworkspace-app-azdrive = Files, here and in the cloud
azworkspace-app-azpasswordmanager = Passwords, encrypted
azworkspace-app-azmaps = Maps and routes
azworkspace-app-azclock = Alarms, timers and the world clock
azworkspace-app-azcalculator = Calculations, dates and units
azworkspace-app-azcode = Edit code
azworkspace-app-azterm = Terminal
azworkspace-app-azmonitor = What your computer is doing
azworkspace-app-azdashboard = Orders and figures in tables and charts
azworkspace-app-azerp = Assets and records of a business

## The installed apps
azworkspace-install-title = Install apps
azworkspace-install-start = Install apps
azworkspace-app-checking = { $installed }, checking
azworkspace-app-working = { $installed }, working
azworkspace-app-up-to-date = { $installed }, up to date
azworkspace-app-available = { $installed } → { $available }
azworkspace-app-staged = { $installed } → { $available }, ready
azworkspace-app-skipped = { $installed }, { $available } skipped
azworkspace-app-failed = { $installed }, check failed
azworkspace-app-retired = { $installed }, no longer updated
azworkspace-check = Check for updates
azworkspace-update-all = { $count ->
    [0] Update all
   *[other] Update all ({ $count })
}
azworkspace-busy = Wait until the current work is done.
azworkspace-nothing-to-update = All apps are already up to date.
azworkspace-no-apps = No apps installed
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
azworkspace-uninstall-text = Removes the app and its previous version from this computer. Documents and settings stay.
azworkspace-owner-elsewhere = Not installed by Azlin Workspace
azworkspace-owner-readonly = Installed for all users
azworkspace-update-through = Update through { $manager }
azworkspace-uninstall-through = Uninstall with { $manager }
azworkspace-copied-command = Copied: { $command }
azworkspace-updated = { $app } is now { $version }.
azworkspace-update-failed = { $app } was not updated: { $reason }
azworkspace-reverted = { $app } is back to { $version }. Version { $skipped } is skipped from now on; a newer one is offered again.
azworkspace-uninstalled = { $app } was uninstalled
azworkspace-all-up-to-date = Every app is up to date.
azworkspace-updates-found = { $count ->
    [one] One update is available.
   *[other] { $count } updates are available.
}
azworkspace-check-failed = A check failed: { $reason }

## The update settings
azworkspace-settings = Update settings
azworkspace-back-to-apps = Back to apps
azworkspace-settings-every-app = Every app
azworkspace-settings-each-app = Each app
azworkspace-settings-channel = Channel
azworkspace-settings-this-computer = This computer
azworkspace-settings-folder = Install folder
azworkspace-settings-source = Update source
azworkspace-source-placeholder = https://.../{"{app}"}/{"{channel}"}.json
azworkspace-source-none = No update source configured yet. Enter the URL for your Azlin update manifests to install or update apps.
azworkspace-source-info = The apps and their updates come from this address. {"{app}"} stands for the app (azwriter), {"{channel}"} for its channel (stable or beta). Apps from a package manager are updated by it.
azworkspace-source-not-web = An update source is a web address that starts with https:// (or http://).
azworkspace-source-unset = none
azworkspace-source-unset-reason = Set an update source in the settings first.
azworkspace-ready-no-source = Set an update source on the Updates page first: the apps are fetched from it.
azworkspace-ready-no-key = Updates are not available in this build: it carries no update signing key, so no app can be fetched.
azworkspace-settings-signatures = Signature check
azworkspace-settings-signed = Every release must be signed by Azlin's update key.
azworkspace-settings-digest-only = Test build: releases are not signed, only the checksum of a download is checked.
azworkspace-settings-unavailable = Updates are not available in this build: it carries no update signing key, so no app can be installed or updated.
azworkspace-settings-window = Background updates
azworkspace-settings-any-time = Any time
azworkspace-settings-saved = Saved

## The wizard pages' own words
azworkspace-destination-field = Destination folder
azworkspace-browse = Browse...
azworkspace-eye-show = Show
azworkspace-eye-hide = Hide
azworkspace-destination-dialog = Choose folder
azworkspace-space-required = Space required:
azworkspace-space-available = Space available:
azworkspace-destination-empty = Choose a folder to install into.
azworkspace-destination-short = There is not enough free space on the drive.
azworkspace-show-details = Show details
azworkspace-hide-details = Hide details

## The first page's storage question
azworkspace-storage-title = Storage location
azworkspace-storage-server = Storage server
azworkspace-storage-server-placeholder = storage.azlin.io
azworkspace-storage-drive = Team drive ID
azworkspace-storage-drive-placeholder = Optional
azworkspace-storage-default = Leave empty for Azlin storage (storage.azlin.io). The backup is encrypted.
azworkspace-storage-server-invalid = The storage server is a web address, such as storage.example.com.
azworkspace-storage-drive-invalid = A team drive ID has letters, digits, hyphens and underscores, at most 64.

## Problems of the administration core (libs/workspace-core): looking up names
azworkspace-dns-name-invalid = “{ $name }” is not a valid name. A name has letters, digits and hyphens, in parts separated by dots.
azworkspace-dns-asked = Checked with public DNS servers: { $servers }
azworkspace-dns-unreachable = No answer from the name server { $server }.
azworkspace-dns-server-error = The name server answered with the error code { $code }.
azworkspace-dns-truncated = The answer for { $name } was too big to read.
azworkspace-dns-answer-malformed = The name server's answer could not be read.

## Problems of the administration core: the link to your name provider
azworkspace-dc-no-zone = { $name } is a top-level domain ending. Enter your full domain name, such as example.org.
azworkspace-dc-no-servers = No name servers were found for { $name }. Check the spelling, or buy the domain first.
azworkspace-dc-endpoint-invalid = The provider gave an address that cannot be used.
azworkspace-dc-url-not-https = The provider's page is not an https address. It was not opened.
azworkspace-dc-settings-unreadable = The provider's answer could not be read.
azworkspace-dc-settings-status = The provider answered with status { $status }.
azworkspace-dc-settings-unreachable = { $host } did not answer.
azworkspace-dc-probe-status = The provider answered the question about our DNS records with status { $status }.
azworkspace-dc-no-sync = This provider cannot add the DNS records for you.
azworkspace-dc-no-signer = The signature for the link is not available. Add the DNS records by hand instead.
azworkspace-secret-missing = The administrator's secret could not be read from the server.
azworkspace-dc-signature-algorithm = The signature for the link uses a method no provider checks ({ $algorithm }). Add the DNS records by hand instead.
azworkspace-conflict-dmarc = { $name } has a DMARC record already: { $found }. If ours is added, two are there, and a receiver then reads neither. Remove the old one first.
azworkspace-conflict-tls-report = { $name } already has a DNS record for TLS reports: { $found }. Remove it before you add ours.
azworkspace-conflict-mail-exchanger = { $name } sends mail to { $found } already. Ours would come in addition.
azworkspace-conflict-address = { $name } points to { $found } already. Ours would come in addition.
azworkspace-conflict-dkim = { $name } holds another key already: { $found }. Ours is { $wanted }.
azworkspace-conflict-spf = { $name } has an SPF record already: { $found }. The provider adds ours to it.
azworkspace-conflict-alias = { $name } points to { $found } already. Mail programs would look for their settings there, and ours would replace it.
azworkspace-conflict-service = { $name } has a service record already: { $found }. Ours is { $wanted }.
azworkspace-dc-variables-missing = Something is missing for the DNS records: { $what }.
azworkspace-dc-why-no-provider = The DNS provider of this domain could not be found.
azworkspace-dc-why-unreadable = The provider did not say how to add DNS records.
azworkspace-dc-why-no-sync = This provider does not add DNS records on a click.
azworkspace-dc-why-no-template = This provider does not know our DNS records yet.
azworkspace-dc-why-unchecked = We could not check whether this provider knows our DNS records.
azworkspace-dc-why-no-signer = The signature for the link is not available yet.

## Problems of the administration core: keys and the connection to a server
azworkspace-ssh-key-invalid = Not a valid private key.
azworkspace-ssh-key-is-public = This is a public key. Choose the private one.
azworkspace-ssh-key-passphrase = This key is protected by a passphrase. Use a key without one, or let the app create a key.
azworkspace-ssh-key-putty = This is a PuTTY key. Save it as an OpenSSH key first.
azworkspace-ssh-key-too-big = The key is longer than { $max } bytes. A key is much shorter.
azworkspace-ssh-key-unreadable = The key file { $path } could not be read.
azworkspace-ssh-key-write-failed = The key could not be saved in { $folder }.
azworkspace-ssh-host-rotate-failed = The server kept the host key of the order. Azlin tries again at the next connection.
azworkspace-ssh-random-failed = Could not generate random bytes for a key.
azworkspace-ssh-host-invalid = Enter a valid server hostname or IP address.
azworkspace-ssh-user-invalid = Enter a valid server username.
azworkspace-ssh-port-invalid = The port must be a number from 1 to 65535.
azworkspace-ssh-no-client = No ssh client found on this computer. Install OpenSSH Client first.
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
azworkspace-install-version = { $version } is not a version number such as v1.3.2.

## Checks of the administration core: a server that runs
azworkspace-check-service-running = The mail server is running ({ $version }).
azworkspace-check-service-stopped = { $state ->
    [failed] The mail server stopped with an error.
    [activating] The mail server is starting.
   *[other] The mail server is not running.
 }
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
azworkspace-install-step-connect = Sign in to server
azworkspace-install-step-host-check = Check server
azworkspace-install-step-download = Download mail server
azworkspace-install-step-service = Set up service
azworkspace-install-step-configure = Set up domain and mail ports
azworkspace-install-step-firewall = Open mail ports
azworkspace-install-step-verify = Test mail server

## The saved workspace
azworkspace-limit-name = The name was cut to { $max } characters.
azworkspace-limit-servers = A workspace holds at most { $max } servers.
azworkspace-limit-domains = A workspace holds at most { $max } domains.
azworkspace-limit-people = A workspace holds at most { $max } people.
azworkspace-model-server-exists = { $host } is already in the list.
azworkspace-model-domain-exists = { $name } is already in the list.
azworkspace-model-person-exists = { $address } is already there.
azworkspace-model-last-owner = A workspace needs at least one owner.
azworkspace-model-last-owner-account = No other owner has an account yet: nobody could open this workspace.
azworkspace-model-local-part = The part before the @ has letters, digits and . _ - + only, at most { $max } characters.
azworkspace-model-unknown = { $what } is not in this workspace.
azworkspace-model-newer = The file { $path } was saved by a newer version of this app. It was not opened.
azworkspace-model-not-read = Could not read { $path }. Nothing is saved until it can be read. Start AzWorkspace again then.
azworkspace-model-unreadable = Could not read workspace file { $path }. Existing data was kept intact.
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
azworkspace-groups-act-create = Create subgroup
azworkspace-groups-act-rename = Rename group
azworkspace-groups-act-move = Move group
azworkspace-groups-act-archive = Archive or restore group
azworkspace-groups-act-delete = Delete empty group
azworkspace-groups-act-add = Add person
azworkspace-groups-act-remove = Remove person
azworkspace-groups-act-role = Name admins and owners
azworkspace-groups-act-policy = Make rules stricter
azworkspace-groups-rule-devices = Devices per person
azworkspace-groups-rule-signin = Sign-in duration
azworkspace-groups-rule-approval = Approval of new devices
azworkspace-groups-rule-sso = Single sign-on
azworkspace-groups-rule-passkey = Recovery with passkey
azworkspace-groups-rule-audit = Audit log
azworkspace-groups-rule-browser = Browser devices
azworkspace-groups-rule-sharing = External sharing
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
azworkspace-groups-value-approval-quorum = Own device or two admins
azworkspace-groups-value-approval-self = Own device only
azworkspace-groups-value-audit-none = Only admin changes
azworkspace-groups-value-audit-admin = Admin actions
azworkspace-groups-value-audit-summary = Summary of accesses
azworkspace-groups-value-audit-full = Every access
azworkspace-groups-value-sharing-allowed = Allowed
azworkspace-groups-value-sharing-inside = Inside workspace only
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
azworkspace-groups-name-empty = Enter a group name.
azworkspace-groups-name-taken = Another group here is called { $name }.
azworkspace-groups-cycle = A group cannot go into itself or into a group inside it.
azworkspace-groups-move-loosens = This move would loosen the rules of a subgroup. An admin of the workspace has to do it.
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
azworkspace-groups-heal-everyone = The group Everyone was there twice. One is left.
azworkspace-groups-heal-duplicate = Two groups had the same id. One of them was dropped.
azworkspace-groups-heal-cap = { $count } groups over the limit of { $max } were dropped.
azworkspace-groups-heal-parent = { $count } groups had no valid parent. They are on the top level now.
azworkspace-groups-heal-members = { $count } memberships of people or groups that are gone were dropped.
azworkspace-groups-heal-cap-members = { $count } memberships over the limit of { $max } were dropped.

## Problems of the install and of the mailboxes
azworkspace-install-blocked = The install cannot start. Check “{ $why }” first.
azworkspace-install-failed = The step “{ $step }” stopped with code { $code }. { $detail }
azworkspace-install-checksum = The file { $file } does not match its checksum. It was not used.
azworkspace-install-download = The file { $file } could not be downloaded. Try again later.
azworkspace-install-not-checked = Azlin has not checked version { $version } yet and does not install it.
azworkspace-install-program-newer = The server has azdrive { $version }, which is newer than the one of this AzWorkspace. Update AzWorkspace first.
azworkspace-install-other-release = The files of version { $version } on the server were changed. Azlin installed nothing over them.
azworkspace-install-tools-missing = These programs are missing on the server, and could not be installed: { $tools }.
azworkspace-install-recovery = The mail server did not start for its setup. Look at the server's log.
azworkspace-install-archive = The downloaded file did not hold the mail server.
azworkspace-install-not-running = { $state ->
    [failed] The mail server stopped with an error after the install.
    [activating] The mail server is still starting after the install.
    [active] The mail server runs after the install, but does not answer yet.
   *[other] The mail server is not running after the install.
 }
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
azworkspace-ssh-kex-refused = { $host } offers no key exchange that resists quantum computers. It offers: { $offer }. Nothing was sent. Update OpenSSH on the server to version 9.0 or later.
azworkspace-ssh-local-no-pq-kex = The ssh program on this computer knows no key exchange that resists quantum computers. Update OpenSSH to version 9.0 or later.
azworkspace-check-kex-strong = The connection to the server uses { $kex }, which resists quantum computers.
azworkspace-check-kex-weak = The connection to the server uses { $kex }, which does not resist quantum computers. A rule you made allows it.

# Check mode of the install steps: what a look at the server found
azworkspace-check-no-answer = The server did not say whether the step “{ $step }” is done.
azworkspace-install-step-has-no-script = The step “{ $step }” has no script of this kind on the server.
azworkspace-drift-file = The file { $what } is different from what Azlin would write.
azworkspace-drift-dir = The folder { $what } has other rights or another owner than Azlin sets.
azworkspace-drift-binary = The program { $what } is not the one Azlin installed.
azworkspace-drift-unit = The service file { $what } is different from what Azlin would write.
azworkspace-drift-version = Another version is installed: { $what }.
azworkspace-drift-checksum = The file { $what } was changed after it was installed.
azworkspace-drift-listener = The mail server is no longer listening on “{ $what }”.
azworkspace-drift-domain = The domain { $what } is not on the mail server any more.
azworkspace-drift-dkim = The mail server has no DKIM keys.
azworkspace-drift-account = The mail server has no address { $what }@. Reports about your mail bounce.
azworkspace-drift-register = Any program can register itself for the sign-in at the mail server.
azworkspace-drift-drive = The link to the drive is different: { $what }.
azworkspace-drift-rules = The sync rules are different: { $what }.
azworkspace-drift-credentials = The drive's credentials need attention: { $what }.
azworkspace-drift-other = Server settings differ from expected configuration: { $code }.
azworkspace-missing-file = The file { $what } is not there.
azworkspace-missing-dir = The folder { $what } is not there.
azworkspace-missing-user = The user { $what } does not exist.
azworkspace-missing-port = Port { $what } is not open in the firewall.
azworkspace-missing-binary = The program { $what } is not installed.
azworkspace-missing-unit = The service { $what } is not installed.
azworkspace-missing-running = The service { $what } is not running.
azworkspace-missing-other = Something is missing: { $code }.
azworkspace-drift-action-apply = Apply
azworkspace-drift-action-put-back = Restore
azworkspace-drift-action-keep = Keep
azworkspace-drift-action-check-again = Check again
# The four steps after the mail server; each says in its last sentence how it is undone
azworkspace-install-step-deliver = Install the programs that move your mail to the drive. They are installed and not started. To undo: stop and remove both services and both programs. Mail that waits in their folder stays.
azworkspace-install-step-names = Add the DNS records of your domain. To undo: remove the DNS records that Azlin added. The app lists them.
azworkspace-install-step-drive = Link the server to your drive. The two services start once it has its upload key. To undo: stop the services and remove the link. Mail that is already in the drive stays there.
azworkspace-install-step-sync-rule = Write the rules for the mail sync: what is deleted after it is in the drive, and when. To undo: write the old rules back.
azworkspace-deliver-binaries = The list of programs has no file of azlin-deliver and azdrive for the CPU { $target }.
azworkspace-deliver-binary-bad = The program { $name } cannot be installed: the field { $field } is not valid.
azworkspace-drive-link-bad = The link to the drive cannot be written: the field { $field } is not valid.
azworkspace-rules-bad = The sync rules cannot be written: the field { $field } is not valid.
azworkspace-rules-delete-without-rule = Old mail cannot be copied and then deleted when the mailbox does not delete after the sync.
# Cloudflare
azworkspace-cf-url-refused = The address of the Cloudflare service is not allowed. Only https is.
azworkspace-cf-unreachable = Cloudflare cannot be reached.
azworkspace-cf-token-denied = Cloudflare did not accept the token (code { $code }). It needs the permissions “Zone: Read” and “DNS: Edit” for this domain.
azworkspace-cf-token-inactive = The token is not active. Cloudflare says: { $status }.
azworkspace-cf-error = Cloudflare answered with an error ({ $code }): { $message }
azworkspace-cf-rate-limited = Cloudflare asks to wait { $seconds } seconds before the next call.
azworkspace-cf-answer-unreadable = The answer of Cloudflare could not be read (status { $status }).
azworkspace-cf-too-many = The domain has more than { $max } DNS records. The app does not read so many.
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
azworkspace-view-names = DNS records
azworkspace-view-mailboxes = Mailboxes
azworkspace-view-health = Health
azworkspace-view-apps = Apps
azworkspace-view-channel = Channel
azworkspace-view-storage = Storage
azworkspace-view-services = Account
azworkspace-view-language = Language
azworkspace-sheet = Sheet
azworkspace-sheet-grip = Drag to resize
azworkspace-waiting = Opens next: { $what }
azworkspace-dismiss = Dismiss
azworkspace-keys-waiting = The saved keys are not read yet. They are read when you ask for them.
azworkspace-keys-read = Read saved keys
azworkspace-close = Close
azworkspace-cancel = Cancel
azworkspace-look = Look
azworkspace-check-now = Check now
azworkspace-level-ok = Fine
azworkspace-level-warn = Warning
azworkspace-level-fail = Action required
azworkspace-busy-who = Finding DNS provider
azworkspace-busy-names = Checking DNS records
azworkspace-busy-link = Opening provider
azworkspace-busy-key = Preparing key
azworkspace-busy-server = Checking server
azworkspace-busy-pin = Saving fingerprint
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
azworkspace-status-label = Needs attention
azworkspace-status-fine = Everything is fine
azworkspace-status-look = { $count ->
    [one] 1 item needs attention
   *[other] { $count } items need attention
}
azworkspace-overview-fine = Everything is fine
azworkspace-overview-look = { $count ->
    [one] 1 item needs attention
   *[other] { $count } items need attention
}
azworkspace-overview-checked = Servers checked
azworkspace-overview-not-checked = Not checked yet. Click Check now to inspect your setup.
azworkspace-overview-things = Action items
azworkspace-overview-nothing = Everything looks good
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
azworkspace-tile-mail-trouble = Action required
azworkspace-tile-updates = { $count ->
    [one] One update
   *[other] { $count } updates
}
azworkspace-tile-updates-none = Up to date
azworkspace-mail-state-not-set = Mail is not set up yet.
azworkspace-mail-state-setting-up = Mail is being set up.
azworkspace-mail-state-works = Mail works
azworkspace-mail-state-trouble = Mail needs attention
azworkspace-line-no-mail-server = The DNS records have no mail server to point to yet.
azworkspace-line-install-open = The mail server is not installed yet.
azworkspace-line-dns-missing = { $count ->
    [one] One DNS record is missing or wrong.
   *[other] { $count } DNS records are missing or wrong.
}
azworkspace-line-dns-waiting = { $count ->
    [one] One DNS record is not visible yet. This takes a few minutes.
   *[other] { $count } DNS records are not visible yet. This takes a few minutes.
}
azworkspace-line-dns-advised = { $count ->
    [one] One more DNS record is recommended.
   *[other] { $count } more DNS records are recommended.
}
azworkspace-line-mailbox-open = The mailbox { $address } does not exist yet.
azworkspace-line-updates = { $count ->
    [one] One app has an update.
   *[other] { $count } apps have an update.
}
azworkspace-fix-restart = Restart
azworkspace-fix-open-ports = Open ports
azworkspace-fix-add-lines = Add DNS records
azworkspace-fix-certificate = Get certificate
azworkspace-fix-install-again = Install again

## Domains and their names
azworkspace-domains-none = No domain yet
azworkspace-domain-add-title = Add domain
azworkspace-domain-field = Domain
azworkspace-domain-placeholder = example.org
azworkspace-domain-add = Add
azworkspace-domain-at = DNS at { $provider }
azworkspace-domain-no-provider = DNS provider unknown
azworkspace-domain-fine = All DNS records are there
azworkspace-domain-look = { $count ->
    [one] One DNS record needs attention
   *[other] { $count } DNS records need attention
}
azworkspace-names-back = Back to domains
azworkspace-names-no-lines = Add a mail server first. Then the DNS records are listed here.
azworkspace-names-add-server = Add server
azworkspace-who-title = DNS at { $provider }
azworkspace-who-found = { $provider } can add the DNS records. Sign in there and approve them.
azworkspace-who-at = The DNS is managed at { $provider }.
azworkspace-who-again = Check again
azworkspace-connect-button = Continue to { $provider }
azworkspace-connect-title = { $provider }
azworkspace-connect-done = Check DNS records
azworkspace-connect-browser = Open in browser
azworkspace-checklist-title = Add DNS records at your provider
azworkspace-col-name = Name
azworkspace-col-type = Type
azworkspace-col-should = Value
azworkspace-col-state = State
azworkspace-row-ok = Found
azworkspace-row-waiting = Waiting
azworkspace-row-missing = Missing
azworkspace-row-optional = Optional
azworkspace-row-change = Wrong value
azworkspace-row-could-not-ask = No answer
azworkspace-row-found = Found: { $value }
azworkspace-wrong-title = Wrong value for { $name }
azworkspace-wrong-text = This DNS record at your provider has another value.
azworkspace-wrong-now = Now
azworkspace-wrong-after = Correct value
azworkspace-wrong-copy = Copy new DNS record
azworkspace-dc-signer-unreachable = The signing service did not answer.

## The page for a domain you manage yourself
azworkspace-adv-title = Add DNS records at your provider
azworkspace-adv-enter = I manage my DNS myself
azworkspace-adv-back = Back to provider
azworkspace-adv-servers = Name servers: { $servers }
azworkspace-adv-table = Table
azworkspace-adv-zone = Zone file
azworkspace-adv-ask = Check with
azworkspace-adv-ask-zone = Name servers of the domain
azworkspace-adv-ask-public = Public DNS server
azworkspace-adv-ask-one = Other name server
azworkspace-adv-one-label = Name server
azworkspace-adv-one-placeholder = ns1.example.org
azworkspace-adv-copy-all = Copy all
azworkspace-adv-copy-zone = Copy zone file
azworkspace-adv-copy-again = Copy again
azworkspace-adv-save = Save as file
azworkspace-adv-saved = Saved in { $path }
azworkspace-save-failed = The file could not be written to { $path }.
azworkspace-save-no-dialog = The dialog to save a file did not open: { $why }
azworkspace-save-elsewhere = The file can only be saved on this computer. Choose another folder.
azworkspace-adv-check = Check now
azworkspace-adv-copied = Copied to the clipboard.
azworkspace-adv-sheet-lines = DNS records
azworkspace-adv-sheet-zone = Zone file
azworkspace-adv-last-look = Last checked { $ago }
azworkspace-adv-answered = { $server } answered
azworkspace-adv-silent = { $server } did not answer

## Servers, keys and the code of a server
azworkspace-servers-none = No server yet
azworkspace-server-add = Add server
azworkspace-server-add-title = Add server
azworkspace-server-name = Name
azworkspace-server-name-placeholder = My mail server
azworkspace-server-find = Search this network
azworkspace-server-find-none = No server answered. A server answers when azci runs on it and its firewall lets UDP port 47317 through.
azworkspace-server-find-take = Use
azworkspace-busy-server-find = Searching this network
azworkspace-server-host = Address
azworkspace-server-host-placeholder = 203.0.113.10
azworkspace-server-user = User name
azworkspace-server-user-placeholder = root
azworkspace-server-port = Port
azworkspace-server-port-placeholder = 22
azworkspace-server-connect = Connect
azworkspace-server-remove = Remove from list
azworkspace-server-installed = Installed
azworkspace-server-health = Health
azworkspace-server-works = Works
azworkspace-server-look = { $count ->
    [one] 1 warning
   *[other] { $count } warnings
 }
azworkspace-server-trouble = Action required
azworkspace-server-not-looked = Not checked yet
azworkspace-server-needs-key = Create or paste a key first.
azworkspace-server-key-share = Key for your hosting provider
azworkspace-server-key-kept = Key saved (fingerprint: { $fingerprint }).
azworkspace-server-key-empty = Paste the key first.
azworkspace-key-make = Create key
azworkspace-key-paste = Use my own key
azworkspace-key-title = Own key
azworkspace-key-paste-label = Private key
azworkspace-key-paste-placeholder = -----BEGIN OPENSSH PRIVATE KEY-----
azworkspace-key-use = Use this key
azworkspace-key-copy = Copy key
azworkspace-key-line = { $label } ({ $algorithm })
azworkspace-keys-none = No key yet
azworkspace-hostkey-title = Is this your server?
azworkspace-hostkey-ask = { $host } has this fingerprint. Compare it with the one on your hosting provider's page.
azworkspace-hostkey-note = Stop if they differ.
azworkspace-hostkey-yes = Yes, this is my server
azworkspace-hostkey-no = No, stop
azworkspace-hostkey-changed = The fingerprint of { $host } has changed. Do not go on until you know why.
azworkspace-password-title = Password for mailbox
azworkspace-password-for = Password of { $address }:
azworkspace-password-once = It is shown only once.
azworkspace-password-copy = Copy password
azworkspace-password-new-ask = A new password for { $address }? Every sign-in with the old one ends.
azworkspace-password-new-all = End app passwords, API keys and passkeys too
azworkspace-password-new-go = Create password
azworkspace-password-made-log = { $address } has a new password.
azworkspace-password-no-mailbox = The server has no mailbox { $address }.
azworkspace-password-ended-sessions = Sign-ins with the old password: ended
azworkspace-password-ended-apps = { $count ->
    [one] One app password: ended
   *[other] { $count } app passwords: ended
}
azworkspace-password-ended-keys = { $count ->
    [one] One API key: ended
   *[other] { $count } API keys: ended
}
azworkspace-password-ended-passkeys = { $count ->
    [one] One passkey: ended
   *[other] { $count } passkeys: ended
}
azworkspace-password-ended-programs = { $count ->
    [one] One signed-in program: ended
   *[other] { $count } signed-in programs: ended
}
azworkspace-password-ended-notices = { $count ->
    [one] Notices of new mail to one device: ended
   *[other] { $count } devices with notices of new mail: ended
}
azworkspace-password-kept = { $count ->
    [one] One app password, API key or passkey still signs in
   *[other] { $count } app passwords, API keys and passkeys still sign in
}
azworkspace-password-not-stored = The mail backup of { $address } still uses the old password. Create another password.
azworkspace-password-notices-open = Old devices may still get notifications about new mail to { $address }. Create another password.
azworkspace-password-programs-open = Apps signed in as { $address } may still be open. Create another password.
azworkspace-password-keys-open = The old password, app passwords or keys of { $address } may still work. Create another password.
azworkspace-password-rules-on = { $count ->
    [one] A rule of { $address } is still on. It can send mail elsewhere.
   *[other] { $count } rules of { $address } are still on. They can send mail elsewhere.
}
azworkspace-password-rules-unknown = The rules of { $address } could not be read. They can send mail elsewhere.
azworkspace-password-unsure = The mail server did not answer. The old password of { $address } may not work any more. Create another password.
azworkspace-password-not-a-mailbox = { $address } is a group on the server, not a mailbox.
azworkspace-password-wait = Another password is being made. Try again when it is shown.
azworkspace-activity-none = No recent activity
azworkspace-role-mail = Mail
azworkspace-role-pages = Websites
azworkspace-role-runner = Runner
azworkspace-role-owner = Owner
azworkspace-role-admin = Administrator
azworkspace-role-member = Member
azworkspace-role-guest = Guest
azworkspace-step-done = Done
azworkspace-step-failed = Stopped
azworkspace-step-next = Next
azworkspace-step-later = Later
azworkspace-step-running = Running
azworkspace-step-pending = Waiting

## Mail
azworkspace-people-none = Nobody yet. Add the first person below.
azworkspace-person-add-title = Add person
azworkspace-person-then-share = The person gets a mailbox. Share the workspace on the page People so that they can open it.
azworkspace-person-then-invite = The person gets a mailbox. Invite them on the page People to let them open the workspace.
azworkspace-person-needs-domain = Add a domain first.
azworkspace-person-name = Name
azworkspace-person-name-placeholder = Anna Meyer
azworkspace-person-local = Address before the @
azworkspace-person-local-placeholder = anna
azworkspace-person-add = Add
azworkspace-mailbox-yes = Mailbox made
azworkspace-mailbox-no = Mailbox not made yet
azworkspace-setup-install = Install mail server
azworkspace-setup-names = Add DNS records
azworkspace-setup-certificate = Get certificate
azworkspace-setup-address = Create first mailbox

## Settings

## Graphs and alerts (the metrics of the administration core)
azworkspace-part-servers = Servers
azworkspace-part-mail = Mail
azworkspace-part-drive = Mail backup
azworkspace-part-domains = Domains
azworkspace-part-pages = Websites
azworkspace-part-runners = Runners
azworkspace-part-storage = Storage
azworkspace-part-workspace = Workspace
azworkspace-dash-overview = Overview
azworkspace-dash-servers = Servers
azworkspace-dash-mail = Mail
azworkspace-dash-drive = Mail backup
azworkspace-dash-domains = Domains
azworkspace-dash-pages = Websites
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
azworkspace-metric-server-uptime-seconds = Uptime
azworkspace-metric-server-reboot-needed = Restart needed
azworkspace-metric-server-units-failed = Failed services
azworkspace-metric-server-unit-failed = Service problems
azworkspace-metric-server-journal-errors = Errors in log
azworkspace-metric-server-reach-ms = Time to answer
azworkspace-metric-server-reach-down = Reachability
azworkspace-metric-mail-queue-length = Mail queue
azworkspace-metric-mail-port-closed = Closed mail ports
azworkspace-metric-mail-cert-days = Certificate: days left
azworkspace-metric-mail-dns-drift = Wrong DNS records
azworkspace-metric-mail-delivered-count = Mail saved to storage
azworkspace-metric-mail-failed-count = Mail that failed
azworkspace-metric-mail-rep-rdns-failed = Reverse DNS not confirmed
azworkspace-metric-mail-rep-listed-count = Block lists that name you
azworkspace-metric-mail-rep-bounce-percent = Mail refused for good
azworkspace-metric-mail-rep-dmarc-pass-percent = Mail that passes DMARC
azworkspace-metric-drive-spool-bytes = Waiting mail, size
azworkspace-metric-drive-spool-files = Waiting mail, files
azworkspace-metric-drive-unsynced-oldest-seconds = Age of oldest waiting file
azworkspace-metric-drive-ack-age-seconds = Last answer from storage
azworkspace-metric-drive-storage-down = Connection to storage
azworkspace-metric-drive-failed-files = Files that failed
azworkspace-metric-domain-records-drift = Wrong DNS records
azworkspace-metric-domain-records-missing = Missing DNS records
azworkspace-metric-domain-expiry-days = Domain: days left
azworkspace-metric-domain-dns-ms = DNS lookup time
azworkspace-metric-pages-down = Website reachability
azworkspace-metric-pages-cert-days = Website certificate: days left
azworkspace-metric-pages-requests-minute = Requests per minute
azworkspace-metric-pages-response-ms = Website response time
azworkspace-metric-runner-offline = Runners offline
azworkspace-metric-runner-queue-length = Runner queue
azworkspace-metric-runner-job-seconds = Job time
azworkspace-metric-runner-job-failed-day = Failed jobs in 24 hours
azworkspace-metric-storage-used-bytes = Storage used
azworkspace-metric-storage-plan-bytes = Storage in plan
azworkspace-metric-storage-used-pct = Storage used, share
azworkspace-metric-storage-bill-days = Days until next bill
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
azworkspace-alert-inodes-90-name = Over 90 % of file entries used
azworkspace-alert-mem-90 = { $server } uses { $value } of its memory.
azworkspace-alert-mem-90-name = Memory more than 90 % used
azworkspace-alert-cpu-90 = { $server } has been busy for a while: { $value } of the processor.
azworkspace-alert-cpu-90-name = Processor over 90 %
azworkspace-alert-unit-failed = The service { $unit } on { $server } has stopped.
azworkspace-alert-unit-failed-name = Service stopped
azworkspace-alert-reboot-needed = { $server } needs a restart to finish an update.
azworkspace-alert-reboot-needed-name = Restart needed
azworkspace-alert-cert-14 = The certificate of { $server } ends in { $value }.
azworkspace-alert-cert-14-name = Certificate ends in under 14 days
azworkspace-alert-cert-3 = The certificate of { $server } ends very soon, in { $value }.
azworkspace-alert-cert-3-name = Certificate ends in under 3 days
azworkspace-alert-queue-growing = The mail queue of { $server } keeps growing. { $value } messages wait now.
azworkspace-alert-queue-growing-name = Mail queue growing
azworkspace-alert-port-closed-server = Port { $port } on { $server } is not accepting connections.
azworkspace-alert-port-closed-server-name = Mail port closed on server
azworkspace-alert-port-closed-app = Port { $port } of { $server } cannot be reached from this computer.
azworkspace-alert-port-closed-app-name = Mail port not reachable from here
azworkspace-alert-sync-lag-1h = Mail on { $server } has waited { $value } to reach your storage.
azworkspace-alert-sync-lag-1h-name = Mail backup over an hour behind
azworkspace-alert-sync-lag-1d = Mail on { $server } is not reaching your storage. The oldest has waited { $value }.
azworkspace-alert-sync-lag-1d-name = Mail backup over a day behind
azworkspace-alert-storage-waiting = { $server } is waiting for your storage.
azworkspace-alert-storage-waiting-name = Server waits for storage
azworkspace-alert-storage-down = { $server } cannot reach your storage.
azworkspace-alert-storage-down-name = Storage not reachable from server
azworkspace-alert-failed-files = Some files on { $server } could not be saved to your storage: { $value }.
azworkspace-alert-failed-files-name = Files not saved to storage
azworkspace-alert-drift = The DNS record { $check } of { $domain } is wrong.
azworkspace-alert-drift-name = Wrong DNS record
azworkspace-alert-drift-required = The DNS record { $check } of { $domain } is missing or wrong.
azworkspace-alert-drift-required-name = Required DNS record missing or wrong
azworkspace-alert-domain-expiry-30 = { $domain } ends in { $value }. Renew it soon.
azworkspace-alert-domain-expiry-30-name = Domain ends in under 30 days
azworkspace-alert-domain-expiry-7 = { $domain } ends very soon, in { $value }. Renew it now.
azworkspace-alert-domain-expiry-7-name = Domain ends in under 7 days
azworkspace-alert-pages-down = The website { $page } does not answer.
azworkspace-alert-pages-down-name = Website does not answer
azworkspace-alert-runner-offline = The runner { $runner } is offline.
azworkspace-alert-runner-offline-name = Runner offline
azworkspace-alert-custom = { $name }: { $value }. The limit is { $limit }.
azworkspace-gap-app-only-queue = The mail queue is read only while this app is open.
azworkspace-gap-app-only-certificate = The certificate is read only while this app is open.
azworkspace-gap-app-only-ports-outside = The mail ports are tried from this computer only while this app is open.
azworkspace-gap-app-only-storage = The link to your storage is looked at only while this app is open.
azworkspace-gap-dns = The DNS of { $domain } did not answer.
azworkspace-gap-domain-expiry = The end date of { $domain } is not known.
azworkspace-gap-drive-deliver = The state of the mail backup could not be read.
azworkspace-gap-drive-missing = The program for the mail backup is not on this server.
azworkspace-gap-drive-upload = The upload to your storage could not be read.
azworkspace-gap-mail-cert = The end of the certificate could not be read.
azworkspace-gap-mail-host = No mail server is set up on this server.
azworkspace-gap-mail-queue = The mail queue could not be read.
azworkspace-gap-pages-none = No websites are set up yet.
azworkspace-gap-runners-none = No runners are set up yet.
azworkspace-gap-storage-none = This app cannot read the storage account yet.
azworkspace-gap-sampler-missing = The history program is not on this server. History is kept only while this app is open.
azworkspace-gap-sampler-old = The history program on this server is too old. History is kept only while this app is open.
azworkspace-gap-sampler-none = No values from the server yet. History is recorded only while this app is open.
azworkspace-gap-sampler-stale = The server has stopped recording. History is recorded only while this app is open.
azworkspace-gap-script-unreadable = The server answered, but its answer could not be read (code { $code }).
azworkspace-gap-source-failed = Something went wrong while this was being read.
azworkspace-monitor-name-invalid = The name of a metric is empty, too long or has a character that is not allowed.
azworkspace-monitor-label-key-invalid = The name of a label is not allowed.
azworkspace-monitor-label-too-long = The value of a label is too long or has a control character. The limit is { $max } bytes.
azworkspace-monitor-too-many-labels = A series has more than { $max } labels.
azworkspace-monitor-too-many-series = History reached its limit of { $max } series; new series were skipped.
azworkspace-monitor-not-finite = Skipped a non-numeric value.
azworkspace-monitor-too-many-lines = The answer was cut to { $max } lines.
azworkspace-monitor-too-many-points = The step was raised so that a line has at most { $max } points.
azworkspace-monitor-file-too-big = The history file is bigger than { $max } bytes and was not read.
azworkspace-monitor-file-broken = The history file is damaged. It was put aside and a new one was started.
azworkspace-monitor-file-tail = The end of the history file was damaged and was cut off.
azworkspace-monitor-file-newer = The history file comes from a newer version of this app. It was left alone.
azworkspace-monitor-line-skipped = Skipped an unreadable line in the history file.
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
azworkspace-monitor-limit-title = Title too long: { $max } characters at most
azworkspace-monitor-metric-invalid = This is not the name of a metric.
azworkspace-monitor-no-dashboard = This dashboard is not there.
azworkspace-monitor-no-panel = This panel is not there.
azworkspace-monitor-shipped = A dashboard that comes with the app cannot be changed. Duplicate it first.
azworkspace-monitor-title-empty = Enter title
azworkspace-monitor-limit-rules = You can keep { $max } rules of your own.
azworkspace-monitor-no-rule = This rule is not there, or it comes with the app.
azworkspace-monitor-rule-counter = This number only grows. A rule can ask how much it rises.
azworkspace-monitor-rule-filter = The filter names a label that no metric can have.
azworkspace-monitor-rule-long = Minutes are not kept long enough for this rule. Choose at most { $hours } hours.
azworkspace-monitor-rule-state = Choose Warning or Action required.
azworkspace-monitor-rule-value = This metric never has this value.
azworkspace-monitor-rule-window = Say in how many minutes it rises.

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
azworkspace-graphs-import = Import dashboard
azworkspace-graphs-import-apply = Import
azworkspace-graphs-import-placeholder = Paste JSON here
azworkspace-graphs-imported = The dashboard was imported.
azworkspace-graphs-refresh = Refresh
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
azworkspace-graphs-copied = Copied
azworkspace-graphs-export = Export as JSON
azworkspace-graphs-export-dashboard = Dashboard as JSON
azworkspace-graphs-export-csv = Values as CSV
azworkspace-graphs-csv = Values as CSV
azworkspace-graphs-csv-cut = The file was cut to { $rows } rows.
azworkspace-graphs-move-left = Move left
azworkspace-graphs-move-right = Move right
azworkspace-graphs-move-up = Move up
azworkspace-graphs-move-down = Move down
azworkspace-graphs-editor-add = Add panel
azworkspace-graphs-editor-edit = Edit panel
azworkspace-graphs-field-title = Title
azworkspace-graphs-field-metric = Number to show
azworkspace-graphs-field-kind = Kind of chart
azworkspace-graphs-field-agg = How values are combined
azworkspace-graphs-field-by = Lines
azworkspace-graphs-field-warn = Warning at
azworkspace-graphs-field-fail = Action required at
azworkspace-graphs-field-direction = Alert when value is
azworkspace-graphs-limit-above = above limit
azworkspace-graphs-limit-below = below limit
azworkspace-graphs-limit-above-name = { $level }: above { $value }
azworkspace-graphs-limit-below-name = { $level }: below { $value }
azworkspace-graphs-by-every = One line per series
azworkspace-graphs-by-one = One line for all
azworkspace-graphs-by-label = One line per { $label }
azworkspace-graphs-gaps = What is missing
azworkspace-graphs-no-data = No data yet
azworkspace-graphs-no-data-invented = Sample data preview (not connected to a live server).
azworkspace-graphs-no-panels = This dashboard has no panels yet. Add one.
azworkspace-graphs-picked = { $name }: { $value } at { $time }
azworkspace-graphs-as-of = Measured { $ago }
azworkspace-graphs-more-series = { $count ->
    [one] One more line is not drawn.
   *[other] { $count } more lines are not drawn.
}
azworkspace-graphs-history-note = Times are in UTC.
azworkspace-monitor-install = Record history on server
azworkspace-monitor-installing = Setting up history
azworkspace-monitor-installed = The server records the history every minute, also while this app is closed.
azworkspace-monitor-install-needs-key = Add a key and confirm the fingerprint of the server first.
azworkspace-monitor-install-no-program = The backup program is not on this server yet. Set up the mail backup first.
azworkspace-monitor-install-old-program = The program on this server is too old for the history. Update it first.
azworkspace-monitor-install-failed = History could not be set up on the server (code { $code }).
azworkspace-monitor-threshold-invalid = A limit must be a number.
azworkspace-monitor-rule-when = { $metric } { $op } { $value }
azworkspace-monitor-rule-rises = { $metric } rises by { $value } within { $minutes } minutes
azworkspace-monitor-rule-for = { $minutes ->
    [one] for one minute
   *[other] for { $minutes } minutes
}
azworkspace-alerts-none = No active alerts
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
azworkspace-alerts-silence-hour = Mute for 1 hour
azworkspace-alerts-silence-day = Mute for 1 day
azworkspace-alerts-silences = Silenced
azworkspace-alerts-silence-line = { $rule } is silenced until { $until }.
azworkspace-alerts-every-rule = Every rule
azworkspace-alerts-unsilence = Unmute
azworkspace-alerts-rules = Rules
azworkspace-alerts-turn-off = Turn off
azworkspace-alerts-turn-on = Turn on
azworkspace-alerts-look = Warnings
azworkspace-alerts-broken = Action required
azworkspace-alerts-history = History
azworkspace-alerts-history-none = No past alerts recorded.
azworkspace-alerts-did-fire = fired
azworkspace-alerts-did-resolve = resolved
azworkspace-alerts-did-ack = was marked as seen
azworkspace-alerts-did-silence = was silenced

## Email at your own domain
azworkspace-email-step-domain = Domain
azworkspace-email-step-server = Server
azworkspace-email-step-install = Mail server
azworkspace-email-step-records = DNS records
azworkspace-email-step-mailbox = First mailbox
azworkspace-email-step-done = Done
azworkspace-email-look-up = Look up
azworkspace-email-quick-running = Looking it up…
azworkspace-email-domain-empty = Enter your domain first.
azworkspace-email-company = DNS provider
azworkspace-email-server-none = Your mail needs a server that is always on.
azworkspace-email-install-needs-server = Add a server first.
azworkspace-email-install-open = Keep this window open.
azworkspace-email-records-wait = Waiting for the DNS records
azworkspace-email-address = Address
azworkspace-email-address-placeholder = anna
azworkspace-email-address-empty = Enter the address first.
azworkspace-email-done = Mail for { $domain } is set up on your server.
azworkspace-email-signin-title = Sign in with mail app
azworkspace-email-signin-user = User name
azworkspace-email-signin-server = Mail server
azworkspace-email-signin-imap = Incoming port (IMAP)
azworkspace-email-signin-smtp = Outgoing port (SMTP)
azworkspace-email-signin-password = Lost the password? Create another one under Mail.
azworkspace-busy-install = Installing mail server
azworkspace-busy-health = Checking mail server
azworkspace-health-not-looked = Not checked yet
azworkspace-health-looked = Last checked { $ago }
azworkspace-health-state-done = OK
azworkspace-health-state-kept = Different, and kept
azworkspace-health-state-needed = Not done yet
azworkspace-health-state-differs = Differs
# Who looks after your domain (presets)
azworkspace-choice-native-reason = You stay in this app.
azworkspace-choice-no-domain = I have no domain yet
azworkspace-choice-do-not-know = I do not know
azworkspace-choice-manage-myself = I manage my DNS myself
azworkspace-preset-cloudflare-where = DNS, Records, Add record.
azworkspace-preset-cloudflare-trap = Mail records must be “DNS only”. Leave the orange cloud off for them.
azworkspace-preset-godaddy-where = Domain Portfolio, your domain, DNS, Add New Record.
azworkspace-preset-godaddy-trap = A domain with Domain Protection needs extra identity checks before you can change it.
azworkspace-preset-namecheap-where = Domain List, Manage, Advanced DNS.
azworkspace-preset-namecheap-trap = The MX record is in “Mail Settings” and needs “Custom MX”. Email Forwarding locks it.
azworkspace-preset-porkbun-where = Domain Management, Details, DNS Records.
azworkspace-preset-porkbun-trap = The parking records (ALIAS, and “*” to pixie.porkbun.com) block new DNS records. Delete them first.
azworkspace-preset-gandi-where = Your domain, DNS Records, Add.
azworkspace-preset-gandi-trap = The shortest time to live is 300 seconds.
azworkspace-preset-ionos-where = Domains and SSL, the gear, DNS, Add Record.
azworkspace-preset-ionos-trap = IONOS may block mail port 25 on a virtual server.
azworkspace-preset-hetzner-where = Console, your project, DNS, the zone, Add.
azworkspace-preset-hetzner-trap = Cloud servers have the mail ports 25 and 465 closed for new accounts. End a mail target with a dot.
azworkspace-preset-ovh-where = Web Cloud, Domain names, the DNS zone, Add an entry.
azworkspace-preset-ovh-trap = Servers of the public cloud may have mail port 25 closed.
azworkspace-preset-squarespace-where = Domains, your domain, DNS, the pencil. This also fits domains that came from Google Domains.
azworkspace-preset-squarespace-trap = Changes take 24 to 48 hours. Change the login email before you delete the old MX record.
azworkspace-preset-strato-where = Kunden-Login, Domains, Domainverwaltung, the gear, DNS. The page is in German.
azworkspace-preset-strato-trap = The MX record needs “Eigener Mailserver”. Its target needs a dot at the end and an A record of its own.
azworkspace-preset-inwx-where = Open the DNS page of your domain at INWX and add the DNS records there.
azworkspace-preset-hostinger-where = Domain portfolio, Manage, DNS.
azworkspace-preset-hostinger-trap = The zone editor works only when the domain uses the name servers of Hostinger.
azworkspace-preset-epik-where = Your domain, Manage, DNS records, add a record.
# What the app finds out about a domain
azworkspace-facts-same = Your domain is at { $host }.
azworkspace-facts-both = Your domain is registered at { $seller }. Its DNS is at { $host }.
azworkspace-facts-host-only = The DNS of your domain is at { $host }.
azworkspace-facts-unknown-with-seller = Your domain is registered at { $seller }. Its name servers are { $servers }. We do not know this provider.
azworkspace-facts-unknown = Its name servers are { $servers }. We do not know this provider.
azworkspace-facts-seller-only = Your domain is registered at { $seller }. Its DNS provider could not be found.
azworkspace-facts-nothing = We found no name servers for { $domain }. Is the name spelled right?
azworkspace-avail-taken = { $name } is taken
azworkspace-avail-free = { $name } appears available. Confirm final availability and price at the registrar.
azworkspace-avail-cannot-tell = Could not verify availability for { $name }. Check directly at the registrar.
azworkspace-avail-leaving = The registry says this name is on hold or about to be deleted.
azworkspace-avail-no-service = This ending has no public check. Check at the registrar.
azworkspace-wait-ask-yours = { $domain } was registered in { $year }. Is it yours?
azworkspace-wait-ask-yours-no-year = { $domain } was registered some time ago. Is it yours?
azworkspace-wait-registered-no-dns = { $domain } is registered. Its name servers are not there yet.
azworkspace-wait-not-yet = { $domain } is not registered yet.
azworkspace-wait-appeared-at = Your domain is now at { $host }. Continue with { $host }?
azworkspace-wait-appeared-unknown = Your domain now uses the name servers { $servers }. We do not know this provider. Copy the DNS records by hand.
azworkspace-rdap-url-refused = The address of the registry service is not allowed. Only https is.
azworkspace-rdap-unreachable = The registry service cannot be reached.
azworkspace-rdap-rate-limited = The registry service asks to wait { $seconds } seconds.
azworkspace-rdap-status = The registry service answered with the status { $status }.
azworkspace-rdap-answer-unreadable = The answer of the registry service could not be read.
azworkspace-rdap-bootstrap-unreadable = The list of registry services could not be read.
# Advanced: I manage my DNS myself
azworkspace-adv-state-waiting = Not checked yet
azworkspace-adv-state-found = Correct
azworkspace-adv-state-missing = Missing
azworkspace-adv-state-wrong = Another value: { $found }
azworkspace-adv-state-could-not-ask = No answer
azworkspace-adv-state-needs-change = Wrong value
azworkspace-adv-ptr-set-at-server-company = Set at the hosting provider
azworkspace-adv-ptr-wrong = The hosting provider has another name: { $found }
azworkspace-adv-summary = { $found } of { $total } DNS records are correct
azworkspace-adv-zone-hint = Raise the serial of the zone and reload it.
azworkspace-adv-servers-capped = At most { $max } servers are used.
azworkspace-adv-server-invalid = “{ $text }” is not the address of a name server.
azworkspace-zone-no-servers = The domain { $zone } has no name server that we can ask.
azworkspace-zone-not-delegated = The domain { $zone } is not connected to its name servers yet. Enter a server by its address.
azworkspace-zone-server-no-address = The name server { $host } has no address.
azworkspace-zone-ask-failed = Asking this server failed.
# The upgrade card (read only)
azworkspace-upgrade-url-refused = The address of the list of new versions is not allowed. Only https is.
azworkspace-upgrade-offline = The list of new versions cannot be reached. The last answer is shown.
azworkspace-upgrade-unreadable = The list of new versions could not be read.
azworkspace-upgrade-rate-limited = The list of new versions asks us to wait. The last answer is shown.
azworkspace-upgrade-status = The list of new versions answered with the status { $status }.
azworkspace-upgrade-available = Stalwart { $installed } installed. { $newest } is available.
azworkspace-upgrade-current = Stalwart { $installed } installed. It is the version Azlin installs.
azworkspace-upgrade-ahead = Stalwart { $installed } installed. It is newer than the version Azlin installs.
azworkspace-upgrade-newest-unknown = Stalwart { $installed } installed. We have not found out the newest version yet.
azworkspace-upgrade-installed-unknown = We could not read the installed version of Stalwart.
azworkspace-upgrade-untested = Azlin has tested versions up to { $tested }. The newest one is not tested yet.
azworkspace-upgrade-security = Security update: { $newest } closes { $count ->
    [one] a known hole
   *[other] { $count } known holes
} in { $installed }.
azworkspace-upgrade-list-bad = The list of checked versions cannot be read (line { $line }).
azworkspace-upgrade-list-old = The list of checked versions is too old, or the clock of this computer is wrong.
azworkspace-upgrade-program = { $name } { $version } installed.
azworkspace-upgrade-program-missing = { $name } is not installed.
azworkspace-upgrade-updates-none = The system is up to date.
azworkspace-upgrade-updates = Updates waiting: { $total }. For security: { $security }.
azworkspace-upgrade-updates-unknown = We cannot tell which system updates wait.
azworkspace-upgrade-restart-needed = A restart is needed.
azworkspace-upgrade-cert-days = The certificate is valid for { $days } days.
azworkspace-upgrade-cert-expired = The certificate has expired.
azworkspace-upgrade-cert-renews = Renews automatically
# Which way the DNS lines are written
azworkspace-path-why-own-servers = Your domain uses your own name servers.
azworkspace-path-own = Copy { $count } DNS records to your own name servers. Azlin checks each one.
azworkspace-path-native = Azlin changes the DNS records at { $provider } with your token.
azworkspace-path-one-click = { $provider } shows the DNS records and asks you to approve them.
azworkspace-path-calm = Copy { $count } DNS records to { $provider }. Azlin checks each one.
azworkspace-path-calm-unknown = Copy { $count } DNS records to your DNS provider. Azlin checks each one.
azworkspace-copy-name = Copy name
azworkspace-copy-value = Copy value
azworkspace-adv-copy-line = Copy DNS record
azworkspace-adv-check-title = Check now
azworkspace-adv-server-found = { $server }: { $found } of { $total } DNS records are correct
azworkspace-adv-not-green = Not correct yet
azworkspace-adv-check-again = Check again
azworkspace-adv-back-to-lines = Back to DNS records
# Page 4: who looks after your domain, a name that is wanted, waiting for it
azworkspace-pick-native-next = Next: connect the { $host } account.
azworkspace-pick-rows-next = Next: add the DNS records at { $host }. Azlin checks each one.
azworkspace-pick-advanced-next = Next: add the DNS records yourself. Azlin checks each one.
azworkspace-pick-show-lines = Show DNS records
azworkspace-pick-need-name = Buy a domain first. Azlin waits for it here.
azworkspace-pick-need-wait = Azlin is waiting for your domain.
azworkspace-name-title = New domain
azworkspace-name-field = Domain you would like
azworkspace-name-placeholder = my-mail.org
azworkspace-name-check = Check
azworkspace-name-empty = Type a name first.
azworkspace-name-looks-free = Looks free
azworkspace-name-taken = Taken
azworkspace-name-cannot-tell = Unknown
azworkspace-name-buy-title = Buy somewhere else
azworkspace-name-copy = Copy domain
azworkspace-name-bought = Domain bought
azworkspace-wait-title = Waiting for { $name }
azworkspace-wait-look = Check now
azworkspace-wait-yes = Yes, mine
azworkspace-wait-no = No, not mine
# The lines at Cloudflare, written with a key the user pastes
azworkspace-cf-title = Add DNS records at { $host }
azworkspace-cf-where = At Cloudflare: My Profile, API Tokens, Create Token, template “Edit zone DNS”, only this domain.
azworkspace-cf-key = Cloudflare token
azworkspace-cf-key-placeholder = Paste here
azworkspace-cf-token-shape = This is not a token. Copy it again from Cloudflare, without spaces.
azworkspace-cf-check = Check access
azworkspace-cf-write = Add DNS records
azworkspace-cf-no-company = The DNS provider of { $domain } is not known.
azworkspace-cf-need-check = Check access first
azworkspace-cf-forget = Forget token
azworkspace-cf-parts = In this order, with a space between them: { $names }
azworkspace-cf-ready = Access works. { $domain } is in the Cloudflare account { $account }. { $count } DNS records will be added.
azworkspace-cf-ready-plain = Access works. { $domain } is at { $host }. { $count } DNS records will be added.
azworkspace-cf-done = { $created } DNS records added, { $kept } were already correct.
azworkspace-cf-replaced = { $count } existing DNS records were replaced: { $names }
azworkspace-cf-conflicts = { $count ->
    [one] One existing DNS record has another value and was not changed: { $names }
   *[other] { $count } existing DNS records have other values and were not changed: { $names }
}
azworkspace-cf-replace = Replace DNS records
azworkspace-cf-replace-note = The existing DNS records are deleted.
azworkspace-busy-cf = Talking to Cloudflare
azworkspace-busy-company = Talking to { $host }

## The Versions tab of the servers (read only)
azworkspace-view-versions = Versions
azworkspace-ago-days = { $count ->
    [one] a day ago
   *[other] { $count } days ago
}
azworkspace-versions-mail = Mail server (Stalwart)
azworkspace-versions-sync = Backup program (azdrive)
azworkspace-versions-system = Operating system
azworkspace-versions-cert = Certificate
azworkspace-versions-released = Released { $date }
azworkspace-versions-changed = Release notes
azworkspace-versions-read-first = Read the release notes first: this version may need a migration.
azworkspace-versions-last-checked = Last checked { $ago }
azworkspace-versions-never = Latest version has not been checked yet.
azworkspace-versions-not-looked = Not checked yet. Press Check now.
azworkspace-versions-facts-failed = We could not read the versions on the server.
azworkspace-versions-command = Run this on the server:
azworkspace-versions-no-key = This server has no key yet.
azworkspace-busy-versions = Reading versions

## Mailboxes, fixes and the certificate
azworkspace-busy-mailbox = Creating mailbox
azworkspace-busy-password = Creating new password
azworkspace-busy-fix = Repairing
azworkspace-fix-not-here = This fix is not made from here.
azworkspace-fix-needs-key = The server needs its key and its code first. Add them on the Servers page.
azworkspace-fix-needs-domain = Add a domain first.
azworkspace-hostkey-server-gone = { $host } is no longer in the list of servers.
azworkspace-browser-not-open = The browser did not open. Address: { $url }
azworkspace-fix-done-restart = The mail server was restarted.
azworkspace-fix-done-open-ports = The ports are open.
azworkspace-fix-done-certificate = Certificate requested. This takes one to two minutes.
azworkspace-mailbox-needs-server = There is no server to make the mailbox on yet. Set up your server first.
azworkspace-mailbox-no-password = The server made the mailbox of { $address } but did not tell the password. Make the mailbox again to get a new one.
azworkspace-mailbox-made-log = The mailbox of { $address } was made.
azworkspace-mailbox-make = Create mailbox
azworkspace-mailbox-new-password = New password
azworkspace-cert-title = Certificate
azworkspace-cert-wait-lines = Not all DNS records are visible yet. The certificate comes after that.
azworkspace-cert-asked = The server is getting the certificate. This takes a minute or two.
azworkspace-cert-get = Get certificate
azworkspace-cert-look = Check again

## Mail to your storage (the Sync tab of Mail)
azworkspace-view-sync = Backup
azworkspace-busy-sync = Checking mail backup
azworkspace-busy-sync-write = Updating server
azworkspace-sync-saved = The server has the new rule.
azworkspace-sync-held-now = Deleting is stopped
azworkspace-sync-released-now = Deleting goes on
azworkspace-sync-needs-server = There is no server to tell yet. Set up your server first.
azworkspace-sync-log-empty = Sync log is empty.
azworkspace-sync-exported = The log was copied.
azworkspace-sync-write-failed = Server rejected the setting change; configuration unchanged.
azworkspace-sync-read-failed = The server did not answer.
azworkspace-sync-nothing = There is no mailbox to copy yet.
azworkspace-sync-nothing-note = Create a mailbox under Mailboxes first.
azworkspace-sync-none-title = Not set up yet
azworkspace-sync-none-lead = Mail is on the server only. Add storage to keep a copy.
azworkspace-sync-add-storage = Add storage
azworkspace-sync-not-looked = Not checked yet
azworkspace-sync-missing-title = Backup program missing on server
azworkspace-sync-idle-title = Waiting for upload key
azworkspace-sync-idle = The backup program is installed and has not started yet. It starts once the server has its upload key.
azworkspace-sync-setting-title = Delete mail from server after backup
azworkspace-sync-setting-lead = The server deletes a message once storage has it and it was checked. Mail apps (IMAP) see what is left on the server.
azworkspace-sync-on = On
azworkspace-sync-off = Off
azworkspace-sync-wait-label = Wait before deleting
azworkspace-sync-delay-none = No wait
azworkspace-sync-delay-hour = 1 hour
azworkspace-sync-delay-day = 24 hours
azworkspace-sync-delay-week = 7 days
azworkspace-sync-delay-month = 30 days
azworkspace-sync-held = Deleting is paused
azworkspace-sync-go-on = Go on deleting
azworkspace-sync-stop = Stop deleting
azworkspace-sync-old-title = Old mail on server
azworkspace-sync-old-lead = { $count ->
    [one] One message was on the server before the backup began. What should happen to it?
   *[other] { $count } messages were on the server before the backup began. What should happen to them?
}
azworkspace-sync-old-keep = Copy and keep
azworkspace-sync-old-delete = Copy, then delete
azworkspace-sync-old-needs-delete = Turn deleting on first.
azworkspace-sync-old-kept = { $count ->
    [one] One old message is copied and stays on the server.
   *[other] { $count } old messages are copied and stay on the server.
}
azworkspace-sync-old-deleted = { $count ->
    [one] One old message is copied, then deleted from the server after it is checked.
   *[other] { $count } old messages are copied, then deleted from the server after they are checked.
}
azworkspace-sync-progress-title = Mail backup
azworkspace-sync-last-copy = Last copy { $ago }
azworkspace-sync-no-copy = Nothing copied yet
azworkspace-sync-not-yet = Not copied yet
azworkspace-sync-count-copying = Being copied
azworkspace-sync-count-waiting = Checked, waiting
azworkspace-sync-count-deleted = Deleted from server
azworkspace-sync-count-kept = Kept on server
azworkspace-sync-problems = { $count ->
    [one] One message was left on the server or could not be copied. See the log.
   *[other] { $count } messages were left on the server or could not be copied. See the log.
}
azworkspace-sync-log-title = Log
azworkspace-sync-export = Copy log
azworkspace-sync-step-seen = noticed
azworkspace-sync-step-sealed = encrypted for storage
azworkspace-sync-step-verified = checked in storage
azworkspace-sync-step-deleted = deleted from server
azworkspace-sync-step-kept = checked, kept on server
azworkspace-sync-step-skipped = left on server
azworkspace-sync-step-failed = could not be copied
azworkspace-sync-code-storage-down = Storage is unreachable. The copy resumes once it is back.
azworkspace-sync-code-storage-denied = The storage refused the sign-in of the server.
azworkspace-sync-code-storage-full = The storage is full or cannot be written to.
azworkspace-sync-code-clock = The clock of the server is wrong. Set it right so that the storage accepts it.
azworkspace-sync-code-credentials = The upload key is missing or has run out. Change it under Mail > Backup.
azworkspace-sync-code-update = Update Azlin on the server.
azworkspace-sync-code-disk = The disk of the server is nearly full. The copy waits.
azworkspace-sync-code-jmap-down = The mail server did not answer the backup program.
azworkspace-sync-code-jmap-denied = The mail server did not accept the password of a mailbox. Create another password under Mailboxes.
azworkspace-sync-code-waiting = The backup program waits for its rules or its storage.
azworkspace-sync-code-large = A message is too large for the storage. It stays on the server.
azworkspace-sync-code-unproven = The storage does not prove what it stored. Switch the bucket to SSE-S3 encryption.
azworkspace-sync-code-unsupported = This storage cannot protect a copy from being written over. Use another storage.
azworkspace-sync-code-trust = The server cannot read its list of blocked certificate authorities, so it connects to nobody.
azworkspace-sync-code-stopped = The backup program is not running.
azworkspace-sync-code-other = The backup program reports { $code }.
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
azworkspace-reg-cap-currency = “{ $currency }” is not a currency. The limits use USD.
azworkspace-reg-confirm-mismatch = What is on the screen is not what you would buy. No purchase was made. Look at { $name } again.
azworkspace-reg-confirm = This charges your Cloudflare account { $price } { $currency } for one year. You cannot undo it. Cloudflare does not refund it.
azworkspace-reg-confirm-premium = { $name } is a premium name. This charges your Cloudflare account { $price } { $currency } for one year. The price is high. You cannot undo it. Cloudflare does not refund it.
azworkspace-reg-currency = Cloudflare quotes the price in { $currency }. Your limit is in { $cap_currency }. No purchase was made.
azworkspace-reg-expired = { $name } ran out on { $date }. Renew it at Cloudflare now.
azworkspace-reg-expires-red = { $name } runs out on { $date }, in { $days } days. Renew it at Cloudflare.
azworkspace-reg-expires-yellow = { $name } runs out on { $date }. Renew it at Cloudflare.
azworkspace-reg-journal-unreadable = The list of your purchases cannot be read. Purchases remain paused until you have looked at your Cloudflare account.
azworkspace-reg-journal-write = The list of your purchases cannot be saved. No purchase was made.
azworkspace-reg-name-invalid = “{ $name }” is not a valid domain name.
azworkspace-reg-no-agreement = Cloudflare wants you to accept its terms first. Do that in your Cloudflare account. No purchase was made.
azworkspace-reg-no-contact = Your Cloudflare account has no contact for the owner of the name. Add one at Cloudflare. No purchase was made.
azworkspace-reg-no-funds = Your Cloudflare account cannot pay this. No purchase was made.
azworkspace-reg-no-payment = Your Cloudflare account has no payment method. Add one at Cloudflare. No purchase was made.
azworkspace-reg-no-price = Cloudflare gave no price for { $name }. No purchase was made.
azworkspace-reg-over-cap = { $price } { $currency } is more than your limit of { $cap } { $currency } per domain. No purchase was made. You can raise the limit under Domains, in the card Spending limits.
azworkspace-reg-over-day = After the { $spent } { $currency } of the last day, { $price } { $currency } is more than your limit of { $cap } { $currency } per day. No purchase was made.
azworkspace-reg-pending = A purchase of { $name } is still open. Look at your Cloudflare account first.
azworkspace-reg-poll-timeout = Cloudflare is still working on { $name }. Azlin looks again when you open it.
azworkspace-reg-premium-off = { $name } is a premium name. Azlin does not sell those. Open the page of Cloudflare.
azworkspace-reg-state-action = Cloudflare needs something from you for { $name }. Open your Cloudflare account.
azworkspace-reg-state-blocked = Cloudflare stopped the purchase of { $name }. Open your Cloudflare account.
azworkspace-reg-state-done = { $name } is yours
azworkspace-reg-state-failed = Cloudflare could not register { $name } ({ $code }): { $message }
azworkspace-reg-state-progress = Cloudflare is registering { $name }.
azworkspace-reg-state-unknown = Cloudflare has no answer for { $name }.
azworkspace-reg-too-many = Check at most { $max } domains at once.
azworkspace-reg-unknown = We do not know yet if the purchase of { $name } went through. Look at your Cloudflare account.
azworkspace-reg-verdict-buy = Available
azworkspace-reg-verdict-not-allowed = Not allowed
azworkspace-reg-verdict-not-api = Cloudflare cannot sell this ending through its API. Open their page.
azworkspace-reg-verdict-not-supported = Cloudflare does not sell this ending.
azworkspace-reg-verdict-premium = Premium: a high price.
azworkspace-reg-verdict-taken = Taken
azworkspace-reg-verdict-unknown = Unknown

# Follow-up lane: the Cloudflare Registrar (WS-22), the key
azworkspace-reg-token-denied = Cloudflare did not accept this token for buying a domain (code { $code }). It needs the permission for the Registrar.

# Follow-up lane: move the DNS to Cloudflare (WS-24)
azworkspace-move-already-cloudflare = { $domain } already uses Cloudflare DNS.
azworkspace-move-zone-elsewhere = { $domain } is already in another Cloudflare account. Sign in to that account, or remove the domain there first.
azworkspace-move-scan-after-switch = { $domain } already uses Cloudflare's name servers. The old DNS records cannot be read any more. Paste your old zone file instead.
azworkspace-move-scan-failed = No server of { $domain } answered. Check your connection and try again, or paste your old zone file.
azworkspace-move-file-capped = The file is too long. The app read { $records } DNS records and { $kilobytes } KB. Split it and paste the rest.
azworkspace-move-new-servers-unreachable = The new name servers cannot be found yet. Wait a little and try again.
azworkspace-move-not-copied = { $count } DNS records are not at Cloudflare yet. Copy them first.
azworkspace-move-session-write = The state of this move could not be saved.
azworkspace-move-session-unreadable = The saved state of this move cannot be read. Start the move again. Nothing at Cloudflare is lost.
azworkspace-move-cannot-redirect = A redirect of your old provider. At Cloudflare this is a redirect rule. Make it there by hand.
azworkspace-move-cannot-dnssec = DNSSEC record skipped (Cloudflare generates its own).
azworkspace-move-cannot-type = A DNS record of type { $type }. The app does not copy this type. Add it at Cloudflare by hand.
azworkspace-move-cannot-directive = The file says { $name }. The app does not follow that. Paste the DNS records themselves.
azworkspace-move-cannot-class = A DNS record of another class than IN. Cloudflare does not take it.
azworkspace-move-cannot-outside = This name is outside your domain and was skipped.
azworkspace-move-cannot-badline = This line could not be read. Check it in your old zone file.
azworkspace-move-cannot-unreadable = The old name servers have an SRV record here that the app cannot read. Paste your old zone file, or add it at Cloudflare by hand.
azworkspace-move-cannot-refused = Cloudflare did not take this DNS record. Add it at Cloudflare by hand.
azworkspace-move-state-copied = Copied
azworkspace-move-state-to-copy = To copy
azworkspace-move-state-different = Different at Cloudflare
azworkspace-move-state-cannot = Cannot be copied
azworkspace-move-state-only-cloudflare = Only at Cloudflare
azworkspace-move-dnssec-off = DNSSEC is off. You can go on.
azworkspace-move-dnssec-on = DNSSEC is on ({ $count } DS records). Turn it off at your registrar first and wait about a day. Otherwise your domain stops working for many people.
azworkspace-move-dnssec-unknown = The app could not check DNSSEC. Make sure it is off at your registrar before you change the name servers.
azworkspace-move-wait-old = The registry still shows the old name servers: { $servers }. This can take minutes, or a day or two.
azworkspace-move-wait-mixed = The registry shows old and new name servers: { $servers }. The change is not finished yet.
azworkspace-move-wait-other = The registry shows other name servers than the old ones and Cloudflare's: { $servers }. Check what you entered.
azworkspace-move-wait-new = The registry shows the Cloudflare name servers. Waiting for Cloudflare to say active.
azworkspace-move-wait-new-asked = The registry shows the Cloudflare name servers. Cloudflare was asked to check. Waiting for it to say active.
azworkspace-move-wait-active = The DNS is at Cloudflare now.

# Follow-up lane: the upgrade of the mail server (WS-21)
azworkspace-upgrade-step-preflight = Check mail server
azworkspace-upgrade-step-hold = Pause incoming mail. Senders try again later.
azworkspace-upgrade-step-stop = Stop mail server
azworkspace-upgrade-step-backup = Back up mail and settings
azworkspace-upgrade-step-replace = Download new version
azworkspace-upgrade-step-start = Start new version
azworkspace-upgrade-step-health = Check that everything works as before
azworkspace-upgrade-step-open = Let mail in again
azworkspace-upgrade-step-rollback = Go back to old version
azworkspace-upgrade-differs-service = { $state ->
    [failed] The mail server stopped with an error.
    [activating] The mail server is starting.
   *[other] The mail server is not running.
 }
azworkspace-upgrade-differs-ready = The mail server runs, but it is not ready. It answered { $code }.
azworkspace-upgrade-differs-port = The mail server does not answer on port { $port } any more.
azworkspace-upgrade-differs-domain = The domain { $domain } is gone from the mail server.
azworkspace-upgrade-differs-key = The signing key { $selector } is gone or has changed.
azworkspace-upgrade-differs-version = The mail server runs { $have }. It should run { $want }.
azworkspace-upgrade-differs-disk = The disk is { $percent } percent full.
azworkspace-upgrade-space = There is not enough room on the server. It needs { $need_mb } MB free and has { $free_mb } MB.
azworkspace-upgrade-stop = The mail server did not stop.
azworkspace-upgrade-not-held = The mail server was started again during the upgrade. Nothing was replaced.
azworkspace-upgrade-busy-server = The server still works on the step before. Try again in a few minutes.
azworkspace-upgrade-place = The mail server keeps its data at { $what }, behind a link, on its own disk or in another folder. Azlin cannot copy it safely and changes nothing.
azworkspace-upgrade-lock = The server could not begin the step. Nothing was changed. Is its memory full?
azworkspace-upgrade-no-copy = The copy from before is no longer in { $backup }. Nothing was changed.
azworkspace-upgrade-backup-count = The copy of your mail is not complete.
azworkspace-upgrade-no-old-program = The old version is not on the server any more. It has to be put there by hand. Your copy is kept.
azworkspace-upgrade-step-failed = The step { $step } failed with the code { $code }. { $detail }
azworkspace-upgrade-unfinished = An earlier upgrade was not finished. Continue it or roll it back first.
azworkspace-upgrade-no-install = Could not determine which mail server version is running.
azworkspace-upgrade-same = The mail server already runs { $version }.
azworkspace-upgrade-unhealthy = The mail server does not work right now. Fix that before you upgrade.
azworkspace-upgrade-nothing-to-continue = No upgrade is waiting.
azworkspace-upgrade-meanwhile = Somebody went on with this upgrade or went back in the meantime. Look at the server again.
azworkspace-upgrade-marker-unreadable = The note about the unfinished upgrade cannot be read.
azworkspace-upgrade-interrupted = The rollback was interrupted.
azworkspace-upgrade-by-user = You went back
azworkspace-upgrade-done = Your mail server runs { $release } now.
azworkspace-upgrade-backup-kept = Your copy from before is in { $backup }.
azworkspace-upgrade-rolled-back = The upgrade did not work. The old version { $version } runs again, with your mail as it was.
azworkspace-upgrade-kept-data = The data of the failed try is in { $kept }.
azworkspace-upgrade-rollback-failed = The old version could not be restored. Do not delete anything on the server.
azworkspace-upgrade-rollback-refused = The old version is not restored yet, and nothing was changed now. Fix this, then roll back again.
azworkspace-upgrade-paused = Incoming mail stays paused.
azworkspace-upgrade-undecided = The new version ran before and does not run now. Azlin restored nothing, because mail may have come in since. Continue, or roll back to the backup.
azworkspace-key-store-failed = The key { $name } could not be read or saved. Try again.
azworkspace-key-store-missing = The key { $name } is not on this computer any more. Add it again.
azworkspace-ssh-agent-unavailable = No ssh-agent available; using built-in SSH connection instead.
azworkspace-ssh-key-paste-needs-store = A pasted key is kept in the keychain of this computer. Use the paste field of the key page.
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
azworkspace-prov-help-porkbun = In your { $provider } account, open API Access and create a key. Then switch on API access for this domain.
azworkspace-prov-help-gandi = In your { $provider } account, make a Personal Access Token. It must be allowed to see and change DNS records.
azworkspace-prov-help-hetzner = In the { $provider } Console, open the project that holds your domain and make an API token that may read and write.
azworkspace-prov-help-godaddy = In the { $provider } developer dashboard, make a Personal Access Token that may change DNS records.
azworkspace-prov-help-epik = In your { $provider } account, open the API settings and create a key. If { $provider } asks for allowed addresses, add the address of this computer.
azworkspace-prov-help-hostinger = In your { $provider } account, open the API settings and create a token.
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
azworkspace-prov-partial = { $done } of { $total } records were added before { $provider } stopped ({ $why }). Run again to finish without creating duplicates.
azworkspace-prov-key-missing = The field { $field } is empty.
azworkspace-prov-key-invalid = The field { $field } is not a key. Paste it again.
azworkspace-prov-keyring = The key could not be kept in the keychain of this computer.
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
azworkspace-people-empty = Nobody yet
azworkspace-people-no-groups = No group
azworkspace-people-role = Role
azworkspace-people-groups = Groups
azworkspace-people-none-open = Choose person
azworkspace-people-may-do = Rights of the role { $role }
azworkspace-people-role-ask = Change the role of { $name } to { $role }?
azworkspace-people-role-gains = They may then: { $list }.
azworkspace-people-role-loses = They may no longer: { $list }.
azworkspace-people-role-same = Permissions remain unchanged
azworkspace-people-role-confirm = Change role
azworkspace-people-role-cancel = No
azworkspace-people-remove = Remove person
azworkspace-people-removed = { $name } was removed
azworkspace-people-act-read = Read shared files and mail
azworkspace-people-act-write = Write shared files
azworkspace-people-act-people = Add and remove people
azworkspace-people-act-servers = Change servers and domains
azworkspace-people-act-owners = Name owners
azworkspace-permissions-workspace = Workspace
azworkspace-permissions-group = Group
azworkspace-permissions-info = A group admin manages the group and every group inside it. A guest changes nothing. Teams and projects take any person. A department takes people who are in no group yet or in its own part of the company.
azworkspace-permissions-read-only = read only
azworkspace-permissions-group-admin = Group admin
azworkspace-permissions-group-owner = Group owner
azworkspace-permissions-workspace-admin = Workspace admin
azworkspace-groups-everyone-name = Everyone
azworkspace-groups-count = { $count ->
    [one] One group
   *[other] { $count } groups
}
azworkspace-groups-counts-once = each person counts once
azworkspace-groups-fold = Fold group
azworkspace-groups-unfold = Unfold group
azworkspace-groups-ends = Ends { $date }
azworkspace-groups-end-none = No end day
azworkspace-groups-end-30 = In 30 days
azworkspace-groups-end-90 = In 90 days
azworkspace-groups-end-365 = In a year
azworkspace-groups-end-clear = No end day
azworkspace-groups-new = New group
azworkspace-groups-none-yet = No group yet
azworkspace-groups-none-open = Choose group
azworkspace-groups-add-person = Add person
azworkspace-groups-add-group = Add subgroup
azworkspace-groups-rename = Rename
azworkspace-groups-move = Move
azworkspace-groups-archive = Archive
azworkspace-groups-restore = Restore
azworkspace-groups-members = Members ({ $count })
azworkspace-groups-inside = Subgroups
azworkspace-groups-no-members = Nobody in this group yet.
azworkspace-groups-via = via { $group }
azworkspace-groups-added = added by { $by }, { $date }
azworkspace-groups-until-date = until { $date }
azworkspace-groups-change = Change
azworkspace-groups-remove = Remove
azworkspace-groups-rules-title = Rules that apply here
azworkspace-groups-rules-rule = Rule
azworkspace-groups-rules-holds = Holds now
azworkspace-groups-rules-from = Comes from
azworkspace-groups-source-workspace = Workspace
azworkspace-groups-held-back = held back
azworkspace-groups-stricter = stricter
azworkspace-groups-held-count = { $count } held back
azworkspace-groups-held-note = A rule here is looser than the group above allows. It is held back.
azworkspace-groups-rules-edit = Edit rules
azworkspace-groups-rules-in = Rules in { $group }
azworkspace-groups-rules-edit-info = Not set: the group above decides.
azworkspace-groups-everyone-info = Everyone in the workspace who is not a guest.
azworkspace-groups-rules-above = Holds above: { $value }
azworkspace-groups-rule-unset = Not set
azworkspace-groups-rule-looser = Looser than the group above allows. It cannot be saved.
azworkspace-groups-rules-clear = Clear all
azworkspace-groups-rules-save = Save rules
azworkspace-groups-back = Back
azworkspace-groups-cancel = Cancel
azworkspace-groups-sheet-group = Group
azworkspace-groups-sheet-person = Person
azworkspace-groups-sheet-add = Add person
azworkspace-groups-sheet-new = New group
azworkspace-groups-sheet-rename = Rename group
azworkspace-groups-sheet-move = Move group
azworkspace-groups-sheet-rules = Group rules
azworkspace-groups-sheet-offboard = Remove person
azworkspace-groups-add-title = Add person to { $group }
azworkspace-groups-add-search = Person
azworkspace-groups-add-search-placeholder = Name or address, then Enter
azworkspace-groups-add-already = already a member: change the role below
azworkspace-groups-add-in = in { $groups }
azworkspace-groups-add-none = Nobody matches
azworkspace-groups-add-more = { $count } more. Type to narrow the list.
azworkspace-groups-add-role = Role
azworkspace-groups-add-role-note = Naming an admin or an owner needs an owner of the group.
azworkspace-groups-until = Until
azworkspace-groups-until-none = No end day
azworkspace-groups-until-7 = 7 days
azworkspace-groups-until-30 = 30 days
azworkspace-groups-until-90 = 90 days
azworkspace-groups-until-365 = 1 year
azworkspace-groups-until-on = The person leaves the group on { $date }.
azworkspace-groups-add-go = Add person
azworkspace-groups-pick-person = Pick a person first.
azworkspace-groups-new-top = New top-level group
azworkspace-groups-new-in = New group in { $group }
azworkspace-groups-rename-title = Rename { $group }
azworkspace-groups-name = Name
azworkspace-groups-name-placeholder = Docs team
azworkspace-groups-kind = Kind
azworkspace-groups-new-go = Create group
azworkspace-groups-rename-go = Rename
azworkspace-groups-move-title = Move { $group }
azworkspace-groups-move-takes = Its subgroups, and the people in them, move with it.
azworkspace-groups-move-into = Move to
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
azworkspace-groups-pick-place = Choose a target first.
azworkspace-groups-offboard-title = Remove { $name }
azworkspace-groups-offboard-go = Remove person
azworkspace-groups-handover-to = { $group }: { $person } takes over.

## The runners (the settings of the company's runner machines)
azworkspace-limit-runners = A workspace holds at most { $max } runners.
azworkspace-runners-not-allowed = Only admins and owners of the workspace may change the runners.
azworkspace-runners-looks-like-value = This looks like a secret, not a name. Type a name such as “PAGES_DEPLOY_KEY”.
azworkspace-runners-secret-name-empty = Enter a secret name.
azworkspace-runners-secret-exists = A secret named { $name } is already in the list.
azworkspace-runners-limit-secrets = At most { $max } secrets allowed.
azworkspace-runners-unknown-secret = This secret is not in the list.
azworkspace-runners-heal = { $count ->
    [one] One entry of the runner settings did not fit any more and was dropped.
   *[other] { $count } entries of the runner settings did not fit any more and were dropped.
}
azworkspace-runners-state-ok = In order
azworkspace-runners-state-unknown = Not checked yet
azworkspace-runners-sign-failed = The settings could not be signed. Reason: { $why }.
azworkspace-runners-settings-bad = Could not read this settings file.
azworkspace-runners-settings-too-big = The settings file is larger than { $max } bytes.
azworkspace-runners-settings-too-new = This settings file has layout { $version }. This app reads up to layout { $newest }.
azworkspace-runners-settings-unverified = The signature of the settings could not be checked. Reason: { $why }.

## The Runners section (the runners, the secret names, the agents, and the compute choice)
azworkspace-section-runners = CI
azworkspace-view-runs = Runs
azworkspace-view-secrets = Secrets
azworkspace-view-agents = Agents
azworkspace-view-times = Durations
azworkspace-view-ci-jobs = CI jobs
azworkspace-server-role = Purpose
azworkspace-advanced-open = Advanced
azworkspace-advanced-close = Close Advanced
azworkspace-advanced-changed = { $count } changed
azworkspace-runner-may = Runs it takes
azworkspace-runner-builds = Builds
azworkspace-runner-tests = Tests
azworkspace-runner-heavy = Heavy runs of other machines
azworkspace-runner-heavy-by-size = On with 4 processors and 8 GB or more
azworkspace-runner-compute = Confidential compute
azworkspace-runner-compute-idle = Only while idle
azworkspace-runner-compute-no-hardware = The processor has no active AMD SEV-SNP or Intel TDX.
azworkspace-runner-secrets = Secrets its runs get
azworkspace-runner-secrets-every = All that azci.json names and the machine approved
azworkspace-runner-senders = Who may send runs
azworkspace-runner-senders-every = Every machine of the network
azworkspace-runner-defaults = Back to defaults
azworkspace-runner-is-default = These are the defaults.
azworkspace-runner-nothing-new = Nothing changed
azworkspace-runner-follows-defaults = Follows the defaults
azworkspace-runner-follows = Follows version { $version }
azworkspace-runner-follows-since = Follows version { $version } since { $day }, { $clock }
azworkspace-runner-older = Version { $version } has not arrived yet.
azworkspace-runner-not-reached = Not reached
azworkspace-runner-stopped = Takes no runs: { $why }
azworkspace-runner-stop-no-network = it is in no network
azworkspace-runner-stop-gone = its settings are missing
azworkspace-runner-stop-older = its settings are older than the ones it had
azworkspace-runner-stop-signature = its settings are not signed by the owner of the network
azworkspace-runner-stop-other-network = its settings are for another network
azworkspace-runner-stop-update = its azci is too old for these settings
azworkspace-runner-stop-damaged = its settings are damaged
azworkspace-runner-stop-system = its disk or keychain gave an error
azworkspace-runner-stop-unknown = it gives a reason that this app does not know
azworkspace-runner-is-agent = Agent: only sends runs
azworkspace-runner-agent-on = { $name } is an agent now.
azworkspace-runner-agent-off = { $name } is no agent any more.
azworkspace-runner-saved = The settings of { $name } are saved.
azworkspace-runner-overtaken = The settings of { $name } were changed elsewhere meanwhile. The page shows the new ones.
azworkspace-runner-gone = This machine is no longer in the network.
azworkspace-runner-no-network = This computer is in no network of runners.
azworkspace-runner-no-owner-key = Only the computer that created the network can change this.
azworkspace-runner-rules-failed = The settings of the runners could not be read or saved. Reason: { $why }.
azworkspace-runners-add = Add runner
azworkspace-runners-empty = No runner yet
azworkspace-runners-sheet-runner = Runner
azworkspace-secrets-add = Add secret
azworkspace-secrets-empty = No secrets yet
azworkspace-secrets-seen-by = Seen by: { $runners }
azworkspace-secrets-rename = Rename
azworkspace-secrets-remove = Remove
azworkspace-secrets-sheet-new = New secret name
azworkspace-secrets-sheet-rename = Rename secret
azworkspace-secrets-sheet-remove = Remove secret
azworkspace-secrets-name = Name
azworkspace-secrets-name-placeholder = PAGES_DEPLOY_KEY
azworkspace-secrets-name-note = Type the name, not the value.
azworkspace-secrets-add-go = Add secret
azworkspace-secrets-rename-go = Rename
azworkspace-secrets-remove-title = Remove { $name }?
azworkspace-secrets-remove-lead = Removes the name from the list.
azworkspace-secrets-remove-go = Remove secret
azworkspace-groups-unnamed = Unnamed group

# Follow-up lane: Epik as a registrar (WS-27)
azworkspace-epik-confirm = This takes { $price } { $currency } from the balance of your Epik account for one year. You cannot undo it. Epik does not refund it.
azworkspace-epik-balance-low = The balance of your Epik account is { $balance } { $currency }, and { $name } costs { $price } { $currency }. No purchase was made. Add money in your Epik account first. Azlin does not take payments.
azworkspace-epik-balance-unreadable = Azlin cannot read the balance of your Epik account. No purchase was made.
azworkspace-epik-premium-api = { $name } is a premium name. Epik does not sell premium names through its API. Open the Epik page.
azworkspace-epik-currency = Epik quotes the price in { $currency }, but your limit is in { $cap_currency }. No purchase was made.
azworkspace-epik-pending = A purchase of { $name } is still open. Look at your Epik account first.
azworkspace-epik-unknown = We do not know yet if the purchase of { $name } went through. Look at your Epik account.
azworkspace-epik-refused = Epik did not take the order for { $name }: { $message } No purchase was made.
azworkspace-epik-state-progress = Epik is registering { $name }.
azworkspace-epik-state-failed = Epik could not register { $name }: { $message }
azworkspace-epik-state-unknown = Epik has no answer for { $name }.
azworkspace-epik-answer-unreadable = Epik sent an answer that Azlin cannot read.
azworkspace-epik-poll-timeout = Epik is still working on { $name }. Azlin looks again when you open it.
azworkspace-epik-verdict-no = Epik does not sell this ending.

# Follow-up lane: get a domain, buy a name at Cloudflare or Epik (WS-23)
azworkspace-buy-start-title = Buy domain
azworkspace-buy-title = Buy { $name }
azworkspace-buy-key-looking = Looking for the key.
azworkspace-buy-key-kept = Key for { $seller } saved.
azworkspace-buy-check = Check pricing
azworkspace-buy-key-forget = Forget key
azworkspace-buy-dns-only = The key for { $seller } can only change DNS records, not register domains. Create a key that can register domains.
azworkspace-buy-key-help-cloudflare = Create an API token in your Cloudflare account that may register domains. Your payment method at Cloudflare pays for the domain.
azworkspace-buy-key-help-epik = Paste the API key of your Epik account. Epik takes the price from the balance of that account.
azworkspace-buy-key-field = API key
azworkspace-buy-key-placeholder = Paste here
azworkspace-buy-key-save = Save key
azworkspace-buy-price = { $price } { $currency }
azworkspace-buy-price-year = { $price } { $currency } for the first year
azworkspace-buy-review = Review purchase
azworkspace-buy-open-seller = Open { $seller }
azworkspace-buy-sending-lead = Sending order
azworkspace-buy-waiting-title = { $name } is being registered
azworkspace-buy-look-now = Check now
azworkspace-buy-open-title = Purchase of { $name } not finished
azworkspace-buy-unknown-title = Was { $name } bought?
azworkspace-buy-unknown-lead = Azlin does not know yet if { $name } was bought at { $seller }.
azworkspace-buy-unknown-note = Check your account at the registrar, then press Check again.
azworkspace-buy-look-again = Check again
azworkspace-buy-dismiss = Not bought
azworkspace-buy-receipt-title = { $name } is yours
azworkspace-buy-label-name = Name
azworkspace-buy-label-paid = Paid
azworkspace-buy-label-bought = Bought on
azworkspace-buy-label-expires = Runs until
azworkspace-buy-label-seller = Registrar
azworkspace-buy-label-price = Price
azworkspace-buy-label-period = Period
azworkspace-buy-label-charged = Charged to
azworkspace-buy-paid = { $price } { $currency }
azworkspace-buy-use = Use { $name }
azworkspace-buy-close = Close
azworkspace-buy-confirm-title = Confirm purchase
azworkspace-buy-charged-cloudflare = Payment method of your Cloudflare account
azworkspace-buy-charged-epik = Balance of your Epik account
azworkspace-buy-premium-line = This is a premium name. It costs far more than a normal name.
azworkspace-buy-caps = Azlin stops a purchase of more than { $one } { $currency }, and of more than { $day } { $currency } in one day.
azworkspace-buy-period = { $years ->
    [one] { $years } year
   *[other] { $years } years
}
azworkspace-buy-not-allowed = Your role may not buy a domain.
azworkspace-buy-open = The purchase of { $name } at { $seller } is not finished. Check it first. No new purchase was started.
azworkspace-buy-sending = An order is being sent. Wait for the answer.
azworkspace-buy-mismatch = The words on the screen do not match the order for { $name }. No purchase was made.
azworkspace-buy-gone = { $name } is not for sale any more. No purchase was made.
azworkspace-buy-gone-sheet = This purchase is not open any more.
azworkspace-buy-key-shape = The key looks wrong. It is one line with no spaces.
azworkspace-buy-key-forgotten = Azlin forgot the key for { $seller }.
azworkspace-buy-keyring = The keychain of this computer did not keep the key for { $seller }. Azlin holds it until you close the app.
azworkspace-buy-no-key = There is no key for { $seller } yet. Paste one first.
azworkspace-buy-no-account = This key sees no Cloudflare account.
azworkspace-buy-many-accounts = This key sees more than one Cloudflare account. Azlin does not guess which one pays. Create a key for one account.
azworkspace-buy-no-answer = The registrar sent no answer for { $name }. No purchase was made.
azworkspace-buy-busy-key = Checking key
azworkspace-buy-busy-look = Checking account
azworkspace-buy-busy-check = Checking price
azworkspace-buy-busy-buy = Sending order
azworkspace-buy-bought = Bought { $name } at { $seller }.
azworkspace-buy-price-changed = The price of { $name } is now { $price } { $currency }. No purchase was made. Read it again and confirm.
azworkspace-buy-dismissed = The purchase is closed. No purchase was made.
azworkspace-buy-dismiss-none = Open orders remain active. A purchase that the registrar works on stays open.
azworkspace-buy-seller-unknown = your registrar
azworkspace-buy-expires-yellow = { $days ->
    [one] { $name } runs out in 1 day, on { $date }. Renew it at { $seller }.
   *[other] { $name } runs out in { $days } days, on { $date }. Renew it at { $seller }.
}
azworkspace-buy-expires-red = { $days ->
    [0] { $name } runs out today, { $date }. Renew it now at { $seller }.
    [one] { $name } runs out in 1 day, on { $date }. Renew it now at { $seller }.
   *[other] { $name } runs out in { $days } days, on { $date }. Renew it now at { $seller }.
}
azworkspace-buy-expired = { $name } ran out on { $date }. Someone else may take it. Renew it at { $seller }.
azworkspace-buy-limits-title = Spending limits ({ $currency })
azworkspace-buy-limit-one = Maximum per domain
azworkspace-buy-limit-day = Maximum per day
azworkspace-buy-limit-placeholder = 50.00
azworkspace-buy-limits-save = Save limits
azworkspace-buy-limits-saved = The limits are saved.
azworkspace-buy-limits-unreadable = The file of your limits cannot be read. The standard limits are in force.
azworkspace-buy-limits-write = The limits cannot be saved. They stay as they were.
azworkspace-buy-limit-shape = A limit is a number, like 50 or 49.90.
azworkspace-buy-busy-limits = Saving limits

# Follow-up lane: the slips of the checklist path, named under a row (WS-27)
azworkspace-adv-hint-doubled-name = A DNS record of this type is at { $found }. Your provider added the domain to the name. Enter only { $name } in the name field.
azworkspace-adv-hint-alias-in-the-way = { $name } is a CNAME of { $target }. No other DNS record can have the same name. Remove the CNAME or use another name.
azworkspace-adv-hint-proxied = Cloudflare's proxy is on for { $name }. Switch the cloud to gray (DNS only), or mail does not reach your server.
azworkspace-adv-hint-quotes = The value of { $name } has quote marks in it. Your provider adds them by itself. Remove the quote marks you typed.
azworkspace-adv-hint-missing-dot = The host of this DNS record needs a dot at the end: { $host } Without it, the domain is added a second time.

# Follow-up lane: "Continue with Cloudflare" (WS-25)
azworkspace-cfsign-not-set-up = Continue with Cloudflare is not set up yet. Use a key instead.
azworkspace-cfsign-setup-invalid = The sign-in settings are not valid: { $field }.
azworkspace-cfsign-random-failed = Azlin could not make a safe random number. Request not started.
azworkspace-cfsign-redirect = The answer did not come back to Azlin. Sign-in failed.
azworkspace-cfsign-denied = Cloudflare sign-in was declined.
azworkspace-cfsign-error = Cloudflare stopped the sign-in: { $reason }
azworkspace-cfsign-state = The answer does not belong to this sign-in. Sign-in failed. Try again.
azworkspace-cfsign-no-code = Cloudflare sent no code. Sign-in failed.
azworkspace-cfsign-code-refused = Cloudflare did not accept the sign-in. Try again.
azworkspace-cfsign-unreachable = Azlin cannot reach Cloudflare. Check your connection and try again.
azworkspace-cfsign-answer-unreadable = Cloudflare sent an answer that Azlin cannot read.
azworkspace-cfsign-not-signed-in = You are not signed in at Cloudflare.
azworkspace-cfsign-expired = Your Cloudflare sign-in has ended. Sign in again.
azworkspace-cfsign-no-refresh = Cloudflare did not offer to keep you signed in. Azlin uses the sign-in for this session only.
azworkspace-cfsign-keyring = Azlin cannot keep the sign-in in the keychain.
azworkspace-cfsign-stored-unreadable = The saved Cloudflare sign-in cannot be read. Sign in again.
azworkspace-cfsign-revoke-failed = Azlin could not tell Cloudflare to end the sign-in. Try again, or remove Azlin in your Cloudflare account.

# Getting a server at the user's own provider account: the order, the guided path, the facts before the order
azworkspace-vm-account-buyvm = BuyVM wants a home address and an order from your own home connection. Staff set the server up by hand. A new account can wait up to 24 hours.
azworkspace-vm-account-digitalocean = { $provider } takes cards and PayPal. Prepaid and virtual cards are not accepted. A new account can be held for a check.
azworkspace-vm-account-hetzner = { $provider } may ask for a copy of an ID, or a payment by card, before the first order.
azworkspace-vm-account-linode = { $provider } wants a phone number for a text message code, and a card or PayPal. A few new accounts are checked by hand.
azworkspace-vm-account-vultr = { $provider } takes cards, PayPal and other payment methods. A new account can be on hold for up to a day.
azworkspace-vm-answer-unreadable = { $provider } sent an answer that Azlin cannot read (status { $status }).
azworkspace-vm-broken = { $provider } says the server { $name } is in the state “{ $why }”. Look at your account there. You can delete the server in Azlin.
azworkspace-vm-cap-changed = The limit was { $was } { $currency }. It is now { $now } { $currency }.
azworkspace-vm-cap-currency-bad = “{ $currency }” is not a currency.
azworkspace-vm-cap-none = No spending limit set for { $currency }. Configure one in Settings before ordering.
azworkspace-vm-cap-too-many = Azlin keeps limits for { $max } currencies at most.
azworkspace-vm-confirm = This starts a bill at your { $provider } account. Server: { $size }, { $system }, in { $place }. Price: { $price } { $currency } a month. The bill runs until you delete the server. Azlin takes no money. { $provider } charges you.
azworkspace-vm-confirm-mismatch = What is on the screen is not what you would order. No order was placed at { $provider }. Look at the offer again.
azworkspace-vm-confirm-tax = This starts a bill at your { $provider } account. Server: { $size }, { $system }, in { $place }. Price: { $price } { $currency } a month, without tax. { $provider } adds the tax. The bill runs until you delete the server. Azlin takes no money. { $provider } charges you.
azworkspace-vm-delete-confirm = This deletes the server { $name } ({ $address }) at { $provider }. Everything on it is lost. You cannot undo it.
azworkspace-vm-delete-no-server = Azlin has no server to delete for { $name }.
azworkspace-vm-delete-not-ours = { $name } is not a server that Azlin made. Azlin does not delete it.
azworkspace-vm-err-account-step = { $provider } needs something from your account first, such as a payment method or a check. Open your account there.
azworkspace-vm-err-duplicate = { $provider } says this name or key is there already: { $message }
azworkspace-vm-err-invalid = { $provider } did not accept the request (status { $status }): { $message }
azworkspace-vm-err-not-found = { $provider } did not find this server or key.
azworkspace-vm-err-other = { $provider } answered with status { $status }: { $message }
azworkspace-vm-err-permission = The token is valid, but { $provider } does not allow this with it. Create a token with write access.
azworkspace-vm-err-quota = Your { $provider } account has no room for another server. Ask { $provider } to raise the limit, or delete a server you do not use.
azworkspace-vm-err-rate = { $provider } asks us to wait { $seconds } seconds. Try again then.
azworkspace-vm-err-server = { $provider } had a problem on its side (status { $status }). It may or may not have done what we asked.
azworkspace-vm-err-token = { $provider } did not accept the token. Paste it again, or create another one.
azworkspace-vm-err-unavailable = { $provider } cannot create this server now: { $message } Choose another size or location.
azworkspace-vm-gone = { $provider } knows no server { $name } any more.
azworkspace-vm-id-bad = Invalid server ID; ignored.
azworkspace-vm-image-missing = { $provider } does not list { $image } now. Pick another system or another provider.
azworkspace-vm-ip-not-address = “{ $text }” is not an IP address. Paste the numbers only, for example 203.0.113.10.
azworkspace-vm-ip-private = { $address } cannot be a server on the internet ({ $kind }). Paste the public address from your provider.
azworkspace-vm-ip-too-long = That is too long for an address. The most is { $max } characters.
azworkspace-vm-ipv4-extra = { $provider } charges extra for the IPv4 address.
azworkspace-vm-ipv4-included = The IPv4 address is in the price.
azworkspace-vm-journal-unreadable = The list of your servers cannot be read. Orders remain paused until you have looked at your provider account.
azworkspace-vm-journal-write = The list of your servers cannot be saved. No order was placed.
azworkspace-vm-key-bad = The SSH key is not a valid public key. No order was placed.
azworkspace-vm-order-button = Order for { $price } { $currency } per month
azworkspace-vm-order-gone = { $provider } does not offer this size in { $place } any more. No order was placed.
azworkspace-vm-order-no-price = { $provider } gave no price. No order was placed.
azworkspace-vm-order-open = The order of { $name } at { $provider } is still open. Check it first. No duplicate order was placed.
azworkspace-vm-order-out-of-stock = { $provider } has no stock in { $place } now. No order was placed.
azworkspace-vm-over-cap = { $price } { $currency } is more than your limit of { $cap } { $currency } for one server. No order was placed. You can raise the limit in the settings.
azworkspace-vm-over-total = Your servers already cost { $committed } { $currency } a month. With { $price } { $currency } more you would pass your limit of { $cap } { $currency }. No order was placed. You can raise the limit in the settings.
azworkspace-vm-poll-timeout = The server is still being made after { $minutes } minutes. Azlin looks again when you open it.
azworkspace-vm-port25-ask-form = Ask { $provider } support to open outgoing port 25. Say what it is for: a mail server for your own domain. Say that SPF, DKIM and DMARC are set.
azworkspace-vm-port25-ask-month = After one month and the first paid invoice, ask { $provider } to open ports 25 and 465. In the console, open your limits and ask for the change.
azworkspace-vm-port25-ask-never = { $provider } does not open port 25. Send mail through a relay on port 587, or use another provider.
azworkspace-vm-port25-ask-ticket = Open a ticket at { $provider } and say what the mail is for: your own domain, with SPF and DKIM, and a small volume. They decide each case.
azworkspace-vm-port25-form = { $provider } may close port 25 on a new account. Support opens it after a short form. Until then the server can receive mail but cannot send it.
azworkspace-vm-port25-month = { $provider } closes port 25 on new servers. It opens after one month of service and a paid first invoice, when you ask. Until then the server can receive mail but cannot send it.
azworkspace-vm-port25-never = { $provider } blocks outgoing mail ports (25, 465, 587) on all servers with no option to open them. This server works for websites and runners, not direct mail.
azworkspace-vm-port25-ticket = { $provider } closes port 25 on new servers. You ask by support ticket, and they decide each case. Until then the server can receive mail but cannot send it.
azworkspace-vm-ptr-app = Azlin sets the reverse DNS.
azworkspace-vm-ptr-fix-app = Azlin sets it when the server is ready. If it shows a problem, set the reverse DNS to your mail name in the { $provider } panel.
azworkspace-vm-ptr-fix-panel = In the { $provider } panel, open the network settings of the server and enter your mail name as reverse DNS.
azworkspace-vm-ptr-fix-record = Add the A record of your mail name first. Then Azlin sets the reverse DNS.
azworkspace-vm-ptr-fix-rename = Name the server in the { $provider } panel exactly like your mail name. { $provider } uses it as reverse DNS.
azworkspace-vm-ptr-panel = You set the reverse DNS in the { $provider } panel. The check list shows where.
azworkspace-vm-ptr-record = Azlin sets the reverse DNS when the A record of your mail name is visible.
azworkspace-vm-ptr-rename = Azlin names the server after your mail name. { $provider } uses it as reverse DNS.
azworkspace-vm-random-failed = The system gave no random numbers for the name of the server. No order was placed.
azworkspace-vm-rdns-name-bad = Enter a valid hostname for reverse DNS.
azworkspace-vm-rdns-no-server = The server has no address yet. The reverse DNS is set when it has one.
azworkspace-vm-scope-digitalocean = In your { $provider } account, create a token with custom scopes. Give it these: droplet create, read and delete, SSH key read and create, image read, regions read and sizes read.
azworkspace-vm-scope-hetzner = In the { $provider } Console, open a project and create an API token with Read and Write. The token belongs to that project only.
azworkspace-vm-scope-linode = In Cloud Manager, make a personal access token. Give it read and write for Linodes and for IPs, and nothing else.
azworkspace-vm-scope-none = This provider has no token. You order on its own page.
azworkspace-vm-scope-vultr = In your { $provider } account, open API and create a key. A { $provider } key has the rights of your whole account, so keep it safe. Azlin keeps it in the keychain of this computer.
azworkspace-vm-tax-excluded = Prices are without tax. The tax is added on your invoice.
azworkspace-vm-tax-included = The price has the tax in it.
azworkspace-vm-tax-unknown = The shop does not say if the price has tax.
azworkspace-vm-token-keyring = The token for { $provider } could not be kept in the keychain of this computer. Paste it again next time.
azworkspace-vm-token-shape = Invalid token format: no spaces allowed, maximum { $max } characters.
azworkspace-vm-unknown = We do not know yet if the order of { $name } went through at { $provider }. Look at your account there.
azworkspace-vm-unreachable = { $provider } cannot be reached. Check your connection.
azworkspace-vm-url-refused = The address of { $provider } is not allowed. Only https is.
azworkspace-vm-watch-blocked = The shop refused the request (status { $status }). Azlin waits longer before the next one.
azworkspace-vm-watch-challenge = The shop asked for a check that a person is there. Azlin stops looking. Open the shop in your browser.
azworkspace-vm-watch-in-stock = { $name } in { $city } is in stock at { $price } USD a month. Open the order page now.
azworkspace-vm-watch-interval = Azlin looks at most once in { $min } minutes.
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
azworkspace-vm-ask-reverse-dns = Reverse DNS that matches your mail name.
azworkspace-vm-ask-spf-dkim-dmarc = SPF, DKIM and DMARC set up for your domain.
azworkspace-vm-ask-use-case = Mail server purpose
azworkspace-vm-ask-volume = How much mail you expect.
azworkspace-vm-chan-in-smtp = Mail in (port 25)
azworkspace-vm-chan-in-ssh = SSH in (port 22)
azworkspace-vm-chan-in-web = Web in (ports 80 and 443)
azworkspace-vm-chan-out-465 = Mail to a relay (port 465)
azworkspace-vm-chan-out-587 = Mail to a relay (port 587)
azworkspace-vm-chan-out-https = HTTPS out (port 443)
azworkspace-vm-chan-out-smtp = Mail out (port 25)
azworkspace-vm-light-closed = Closed
azworkspace-vm-light-closed-at-first = On request
azworkspace-vm-light-covers-mail-in = Port 25 in, and the web ports for the mail name.
azworkspace-vm-light-covers-mail-out = Outgoing port 25. A relay uses port 587 or 465.
azworkspace-vm-light-covers-pages-in = The web ports 80 and 443 in.
azworkspace-vm-light-covers-pages-out = HTTPS out
azworkspace-vm-light-covers-runner-in = SSH in
azworkspace-vm-light-covers-runner-out = HTTPS out, to the code host and the registries.
azworkspace-vm-light-inbound = Inbound
azworkspace-vm-light-not-known = Not known
azworkspace-vm-light-open = Open
azworkspace-vm-light-outbound = Outbound
azworkspace-vm-light-source-both = Some connections were tested with one of your servers on { $day }. The rest is what { $provider } says.
azworkspace-vm-light-source-measured = Tested with one of your servers on { $day }.
azworkspace-vm-light-source-provider = From the pages of { $provider }, read on { $day }.
azworkspace-vm-light-unverified = Not every fact here was read on a page of { $provider }. It may be wrong.
azworkspace-vm-light-why-closed = { $provider } blocks this permanently and does not open it.
azworkspace-vm-light-why-closed-at-first = { $provider } has this closed on a new server. You can ask to open it.
azworkspace-vm-light-why-not-known = We could not find out how { $provider } handles this.
azworkspace-vm-light-why-open = { $provider } has this open on a new server.
azworkspace-vm-reach-blocked = Closed by the provider
azworkspace-vm-reach-capped = Open, but too limited for a mail server
azworkspace-vm-reach-closed-at-first = Closed, can be opened
azworkspace-vm-reach-disputed = Provider pages disagree
azworkspace-vm-reach-open = Open
azworkspace-vm-reach-relay-only = Only through a relay with sign-in
azworkspace-vm-reach-unknown = Not known
azworkspace-vm-role-mail = Mail server
azworkspace-vm-role-pages = Web server
azworkspace-vm-role-runner = Build runner
azworkspace-vm-ticket-domain-bad = Not a valid sending domain name.
azworkspace-vm-ticket-name-cut = The name was cut to { $max } characters.
azworkspace-vm-ticket-need-name = { $provider } wants your first and last name in the request. Enter it first.
azworkspace-vm-ticket-none = { $provider } has no written request for this. Use the page it names.
azworkspace-vm-ticket-purpose-cut = The text was cut to { $max } characters.
azworkspace-vm-ticket-purpose-empty = Briefly describe what the server is used for.
azworkspace-vm-ticket-volume-cut = Lowered message count to { $max }/day to stay within low-volume limits.
azworkspace-vm-wait-days = Up to { $days } days.
azworkspace-vm-wait-hours = Up to { $hours } hours.
azworkspace-vm-wait-instant = At once
azworkspace-vm-wait-month = After a month of service and a paid first invoice.
azworkspace-vm-wait-unstated = The provider does not say how long it takes.
azworkspace-vm-way-checkbox = After the identity check, you turn it on yourself in the { $provider } panel.
azworkspace-vm-way-not-at-all = { $provider } does not open this port.
azworkspace-vm-way-not-needed = Port 25 is already open.
azworkspace-vm-way-panel-rule = Remove the rule that blocks it from the firewall in the { $provider } panel.
azworkspace-vm-way-phone = Call the customer service of { $provider }.
azworkspace-vm-way-ticket = Send a request to the support of { $provider }.
azworkspace-vm-way-unknown = We do not know yet how { $provider } opens it. Ask its support.
azworkspace-vm-way-wait-then-request = { $provider } opens it after a month of service and a paid first invoice. Then you send a request.
azworkspace-vm-orderway-api = Azlin orders the server after you confirm.
azworkspace-vm-orderway-facts = Azlin does not order here. You see what the network allows, to compare.
azworkspace-vm-orderway-guided = You order on the page of the provider. Azlin waits for the server to appear.
azworkspace-vm-stock-in = In stock
azworkspace-vm-stock-none = Not ordered from Azlin
azworkspace-vm-stock-out = Out of stock
azworkspace-vm-stock-unknown = Availability unknown
azworkspace-vm-ask-spf = An SPF record for your domain.
# Outgoing mail through a relay (WS-29)
azworkspace-relay-plain-truth = A relay sees every message you send, and it costs money. It has its own signup and its own rules for new senders.
azworkspace-relay-setup-invalid = The relay settings are not valid: { $field }.
azworkspace-relay-too-many = You can set up { $max } relays at most.
azworkspace-relay-settings-unreadable = Relay settings could not be read; no changes applied.
azworkspace-relay-secret-invalid = The key or password of the relay is empty, too long or has a line break in it. Paste it again.
azworkspace-relay-keyring = Azlin cannot keep the relay key in the keychain of this computer.
azworkspace-relay-secret-unreadable = The saved relay key cannot be read. Paste it again.
azworkspace-relay-check-rdns-not-needed = Your server's reverse DNS does not matter here: { $host } sends your mail using its own addresses.
azworkspace-relay-check-spf-ok = Your SPF record names { $name }: { $include }.
azworkspace-relay-check-spf-missing = Your SPF record does not include { $name } yet. Add { $include } so receiving mail servers accept your messages.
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
azworkspace-relay-probe-ready = { $host } on port { $port } answered, protects the connection and accepted the login.
azworkspace-relay-probe-blocked = Your server cannot reach { $host } on port { $port }. Your hosting company may keep this port closed. Try port 2525 or 465, or ask the relay for another port.
azworkspace-relay-probe-not-smtp = Something answered at { $host } on port { $port }, but it is not a mail server. Check the host and the port.
azworkspace-relay-probe-no-tls = { $host } does not offer to protect the connection on port { $port }. Azlin never sends credentials unencrypted. Try another port.
azworkspace-relay-probe-tls-failed = The protected connection to { $host } on port { $port } did not work, or its certificate is not good. Azlin refuses to send unverified.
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
azworkspace-rep-dnsbl-listed = { $list } lists { $subject } ({ $code }), so some mail servers may reject your messages. Check { $list } for details, fix the issue, then request delisting.
azworkspace-rep-dnsbl-refused = { $list } did not answer the question. It refuses questions that come through big public resolvers, or that ask too much. This is not a listing.
azworkspace-rep-dnsbl-clear = None of { $count } block lists names you.
azworkspace-rep-dnsbl-clear-some = { $count } block lists do not name you.
azworkspace-rep-dnsbl-unclear = Could not query { $lists } (this does not indicate a listing). Try again later.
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
azworkspace-rep-rdns-relay = Not needed: mail sends through your relay, so this server's reverse DNS does not affect delivery.
azworkspace-rep-rdns-ok = The reverse DNS of { $ip } is { $host }, and { $host } points to { $ip }.
azworkspace-rep-rdns-other-name = IP { $ip } resolves to { $host }, which matches, but your mail host is { $wanted }. Ask your hosting provider to update reverse DNS to { $wanted }.
azworkspace-rep-rdns-not-confirmed = The reverse DNS of { $ip } is { $names }, which does not point back to { $ip }. Ask your hosting provider to set it to { $wanted }.
azworkspace-rep-rdns-missing = IP { $ip } has no reverse DNS record. Many providers reject mail from servers without one. Ask your hosting provider to set reverse DNS to { $wanted }.
azworkspace-rep-rdns-unknown = Could not look up reverse DNS for { $ip }. Try again later.
azworkspace-rep-dns-unknown = Azlin could not ask DNS for { $name }. Try again later.
azworkspace-rep-spf-ok = SPF is set at { $name }.
azworkspace-rep-spf-missing = There is no SPF record at { $name }. Without it, many providers put your mail into spam. Add the records of the DNS step.
azworkspace-rep-spf-wrong = The SPF record at { $name } says something else: { $found } Mail from your server may not pass. The DNS step shows the record Azlin wants.
azworkspace-rep-dkim-ok = DKIM is set at { $name }.
azworkspace-rep-dkim-missing = The DKIM key is not in DNS at { $name }. Your mail is signed, but a provider cannot check the signature. Add the records of the DNS step.
azworkspace-rep-dkim-wrong = The DKIM key at { $name } is not the one your server made: { $found } Mail may fail the check.
azworkspace-rep-tls-relay = The connection to the relay is protected.
azworkspace-rep-tls-plain = { $percent } % of your last { $mails } mails left without a protected connection. The other server did not offer protection.
azworkspace-rep-tls-ok = { $percent } % of your last { $mails } mails were sent over a protected connection.
azworkspace-rep-delivery-early = { $mails } mails with an outcome so far. A rate needs at least { $needed }. It is too early to say how delivery goes.
azworkspace-rep-delivery-ok = Delivery looks healthy: { $bounced } % of { $mails } mails bounced and { $deferred } % were delayed.
azworkspace-rep-delivery-bounces = Too many mails bounce: { $bounced } % of { $mails }. The other servers refuse them for good. Look at the addresses you send to, and at the checks above.
azworkspace-rep-delivery-some-bounces = Some mails bounce: { $bounced } % of { $mails }. A few wrong addresses are normal. If it grows, look at the checks above.
azworkspace-rep-delivery-deferred = Other servers ask you to try again later for { $deferred } % of the attempts. New senders are often slowed down. Send less for some days.
azworkspace-rep-warmup-relay = The relay builds up the sending reputation. Follow its rules for new senders.
azworkspace-rep-warmup-new = Your server is { $days } days old. Start small: a few dozen mails a day to people who know you, and grow slowly. Mail providers learn who you are over weeks.
azworkspace-rep-warmup-growing = Your server is { $days } days old. Keep growing slowly, and do not send to many new addresses on one day.
azworkspace-rep-card-gmail-title = Gmail Postmaster Tools
azworkspace-rep-card-gmail-body = Google shows senders how Gmail rates their domain: spam rate and reputation. It needs a free account and a DNS record that proves the domain is yours.
azworkspace-rep-card-snds-title = Microsoft Smart Network Data Services
azworkspace-rep-card-snds-body = Microsoft shows the owner of a server address how Outlook and Hotmail see its mail. It needs a free account and proof that the address is yours.
azworkspace-port25-open = Your server can send mail. Outgoing port 25 is open.
azworkspace-port25-shut = Your server can receive mail, but cannot send yet. Most providers block outgoing port 25 at first.
azworkspace-port25-unclear = Azlin could not tell whether your server can send mail. Try again in a moment.


# Pages: the words of the model (refusals, states, notes).
azworkspace-pages-not-allowed = Only admins and owners of the workspace may change the websites.
azworkspace-pages-unknown = Website not found
azworkspace-pages-limit-pages = A workspace holds at most { $max } websites.
azworkspace-pages-limit-vms = A website can use at most { $max } web servers.
azworkspace-pages-file-empty = Select the website file.
azworkspace-pages-file-too-long = The name of the file may have at most { $max } characters.
azworkspace-pages-file-not-sdt = The file must end in .sdt.
azworkspace-pages-file-name = Enter a filename only, without a folder path.
azworkspace-pages-file-exists = The file { $file } is a website already.
azworkspace-pages-name-empty = Enter a website name.
azworkspace-pages-name-exists = A website named { $name } is in the list already.
azworkspace-pages-mode-link = Share link
azworkspace-pages-mode-proxy = Your servers
azworkspace-pages-mode-cleared-proxy = The address and the web servers of the website were removed. A website with a share link has none.
azworkspace-pages-mode-cleared-link = The share link of the website was removed. A website on your servers has its own address.
azworkspace-pages-address-empty = Enter the website address.
azworkspace-pages-address-invalid = { $name } is not a valid web address. Use a hostname like www.example.org.
azworkspace-pages-address-exists = The address { $name } belongs to another website.
azworkspace-pages-address-needs-proxy = Only a website on your own servers has an address. Any other website is opened with its share link.
azworkspace-pages-vm-needs-proxy = Only a website on your own servers can use web servers.
azworkspace-pages-vm-not-a-vm = That server is not a web server.
azworkspace-pages-link-needs-link = This website is on your own servers and has no share link.
azworkspace-pages-link-empty = Paste the share link.
azworkspace-pages-link-too-long = A share link has at most { $max } characters.
azworkspace-pages-link-spaces = The link has a space or a line break in it. Paste it again, in one piece.
azworkspace-pages-link-not-https = A share link starts with https://.
azworkspace-pages-link-credentials = The link holds a user name. A share link has none.
azworkspace-pages-link-host = The address in the link is not the name of a server.
azworkspace-pages-link-query = The link has a ? before the #. Paste the link as it was made.
azworkspace-pages-link-no-key = The link has no part after a #, so it cannot open a website. Paste the whole link.
azworkspace-pages-link-key = The key after # is missing. Paste the full share link.
azworkspace-pages-link-manifest = The manifest URL in the link must start with https://.
azworkspace-pages-version-unknown = The version { $version } is not in the list.
azworkspace-pages-no-older = There is no older version to go back to.
azworkspace-pages-state-no-link = No share link yet
azworkspace-pages-state-link-ok = Online via share link
azworkspace-pages-state-no-address = No address yet
azworkspace-pages-state-no-vm = No web server yet
azworkspace-pages-state-vm-down = { $vm } does not answer
azworkspace-pages-state-vm-quiet = Check { $vm }
azworkspace-pages-state-cert-ended = Certificate expired
azworkspace-pages-state-cert-soon = { $days ->
    [0] The certificate ends today
    [one] The certificate ends tomorrow
   *[other] The certificate ends in { $days } days
}
azworkspace-pages-state-no-version = No version yet
azworkspace-pages-state-proxy-ok = Online
azworkspace-pages-vm-reporting = Reporting
azworkspace-pages-vm-no-report = No report for 2 minutes
azworkspace-pages-vm-state-ok = Reporting
azworkspace-pages-vm-state-unknown = Not heard from yet
azworkspace-pages-clear-text = { $vm } can read the content of this website.
azworkspace-pages-clear-text-many = These servers can read the content of this website: { $vms }.
azworkspace-pages-heal = { $count ->
    [one] One entry of the website list did not fit any more and was corrected.
   *[other] { $count } entries of the website list did not fit any more and were corrected.
}

# Pages: the section, its tabs, the page, the sheets.
azworkspace-section-pages = Websites
azworkspace-view-pages = Websites
azworkspace-view-pages-vms = Web servers
azworkspace-view-links = Share links
azworkspace-view-requests = Requests
# The requests: people send a page to the admin
azworkspace-busy-requests = Looking for requests
azworkspace-busy-requests-read = Checking website
azworkspace-busy-requests-approve = Publishing website
azworkspace-busy-requests-refuse = Sending answer
azworkspace-requests-place = Shared drive
azworkspace-requests-folder = Shared drive folder
azworkspace-requests-folder-placeholder = /home/ada/Team
azworkspace-requests-name = Your name
azworkspace-requests-name-placeholder = Ada Admin
azworkspace-requests-take = Take requests
azworkspace-requests-me = { $name }, code { $code }
azworkspace-requests-look = Check now
azworkspace-requests-stop = Stop taking requests
azworkspace-requests-title = { $count ->
    [one] 1 request
   *[other] { $count } requests
}
azworkspace-requests-none = No requests
azworkspace-requests-head = { $host }, version { $version }
azworkspace-requests-from = From { $name }, { $date }
azworkspace-requests-new-sender = New sender
azworkspace-requests-taken-name = Name already used by another key
azworkspace-requests-removed = From a removed person
azworkspace-requests-lost-device = From a lost device
azworkspace-requests-review = Review
azworkspace-requests-open = Open
azworkspace-requests-replaced = Replaced by newer request
azworkspace-requests-expired = Expired
azworkspace-requests-withdrawn = Withdrawn
azworkspace-requests-answered = Answered
azworkspace-requests-unreadable = { $count ->
    [one] 1 request cannot be read.
   *[other] { $count } requests cannot be read.
}
azworkspace-requests-more = There are more requests than the list holds.
azworkspace-requests-waiting = Approved, not on every server
azworkspace-requests-following = Later versions go live automatically
azworkspace-requests-ask-again = Ask again
azworkspace-requests-did-ask-again = { $host }: later versions ask again.
azworkspace-requests-put = Publish
azworkspace-requests-sheet = Requested rights
azworkspace-requests-checking = The website is being checked.
azworkspace-requests-not-checked = The website did not pass the check.
azworkspace-requests-files = { $count ->
    [one] 1 file, { $size }
   *[other] { $count } files, { $size }
}
azworkspace-requests-first = First version
azworkspace-requests-compared-with = Compared with version { $version } of { $date }: { $added } files new, { $changed } changed, { $removed } removed
azworkspace-requests-older = Not newer than the live version
azworkspace-requests-nothing-new = Asks for nothing new
azworkspace-requests-ends = Valid until { $date }
azworkspace-requests-other-owner = { $host } has a website of { $name } now.
azworkspace-requests-unknown-live = { $host } has a live website, version { $version }, that this computer does not know. Approve replaces it.
azworkspace-requests-unasked = Which website is at these addresses now is not known.
azworkspace-requests-takes-over = The website gets the stored files and secrets that the servers keep for this address.
azworkspace-requests-hidden = The first version stays hidden until you give it a share of the visitors.
azworkspace-requests-new = New
azworkspace-requests-absent = Not asked for: { $list }
azworkspace-requests-dropped = No longer asked for
azworkspace-requests-opened = No longer closed
azworkspace-requests-packages = Changed packages
azworkspace-requests-package-gone = { $name } removed
azworkspace-requests-goes-to = Goes to: { $networks }
azworkspace-requests-no-network = No server serves this website yet.
azworkspace-requests-compared = I compared the code with { $name }
azworkspace-requests-later = Later versions that ask for nothing new go live too
azworkspace-requests-despite = Approve anyway
azworkspace-requests-approve = Approve
azworkspace-requests-refuse-open = Refuse ...
azworkspace-requests-refuse = Refuse
azworkspace-requests-reason = Reason
azworkspace-requests-reason-placeholder = Price list out of date
azworkspace-requests-back = Back
azworkspace-requests-followed = { $host }: version { $version } asked for nothing new and is live.
azworkspace-requests-did-approve = { $host }: version { $version } is approved and on the servers.
azworkspace-requests-did-no-server = { $host }: version { $version } is approved. No server serves it yet.
azworkspace-requests-did-missed = { $host }: version { $version } is approved. Not reached: { $missed }
azworkspace-requests-did-unsure = { $host }: version { $version } is approved. No answer from { $unsure }. The list of servers shows whether it arrived.
azworkspace-requests-did-missed-and-unsure = { $host }: version { $version } is approved. Not reached: { $missed }. No answer from { $unsure }. The list of servers shows whether it arrived.
azworkspace-requests-did-refuse = { $host }: version { $version } is refused.
azworkspace-requests-did-unsaid = { $host }: version { $version } is answered. The drive did not take the answer yet; it is sent at the next look.
azworkspace-requests-no-server = No server serves { $host } yet.
azworkspace-requests-old-server = A server has an older azproxy without approvals. Update it, then choose “Publish”.
azworkspace-requests-err-off = No folder is set.
azworkspace-requests-err-folder = The folder { $folder } is not there.
azworkspace-requests-err-name = Enter your name
azworkspace-requests-err-reason = Enter a reason
azworkspace-requests-err-compare = Compare the code with the sender first.
azworkspace-requests-err-out = The sender was removed or lost the device. Choose “Approve anyway” first.
azworkspace-requests-err-out-place = The sender of { $host } was removed or lost the device. The version stays off the servers.
azworkspace-requests-err-more = Open the whole list first.
azworkspace-requests-lost = Version { $version } is approved, but its copy cannot be read. Nothing is marked as new.
azworkspace-requests-err-changed = The request changed. Open it again.
azworkspace-requests-err-elsewhere = This computer does not take the requests any more. Choose Take requests to take them here.
azworkspace-requests-err-other-admin = Another key took these requests. Stop taking requests and start again.
azworkspace-requests-err-key = The control key is not available: { $why }
azworkspace-requests-err-drive = The shared drive did not answer: { $why }
azworkspace-requests-err-gone = The website is not on the drive any more.
azworkspace-requests-err-other-file = The website on the drive is not the one that was sent.
azworkspace-requests-err-too-large = The website is too large: { $why }
azworkspace-requests-err-package = The website did not pass the check: { $why }
azworkspace-requests-err-statements = The database statements do not hold together: { $why }
azworkspace-requests-err-ledger = The list of approvals is damaged: { $why }
azworkspace-requests-err-other = It did not work: { $why }
azworkspace-asks-hosts = Addresses
azworkspace-asks-app = App runner
azworkspace-asks-secrets = Secrets
azworkspace-asks-storage = Storage
azworkspace-asks-databases = Database
azworkspace-asks-statements = Database statements
azworkspace-asks-outgoing = Outgoing hosts
azworkspace-asks-php-browser = The PHP of the website runs in the browser, and visitors can read its code
azworkspace-asks-function = Server function { $name } for { $who }: { $code } ({ $rest })
azworkspace-asks-function-in = gets { $list }
azworkspace-asks-function-set = the server sets { $list }
azworkspace-asks-function-out = answers { $list }
azworkspace-asks-function-most = up to { $list }
azworkspace-asks-who-anyone = everyone
azworkspace-asks-who-user = signed-in visitors
azworkspace-asks-mail-self = the visitor
azworkspace-asks-out-server = The server function { $name } reaches { $host }
azworkspace-asks-out-app = The app reaches { $host }
azworkspace-asks-out-line = Through the server to { $host } ({ $kind }), for { $who }
azworkspace-asks-out-mail = Sends mail to { $to }, up to { $visitor } for a visitor and { $site } for the website
azworkspace-asks-exposed = Open to others
azworkspace-asks-closed = Closed
azworkspace-asks-closed-deny = Nobody reaches { $path }
azworkspace-asks-closed-preview = Only a preview link reaches { $path }
azworkspace-asks-closed-limit = Limit for { $path }: { $visitor } for an address, { $site } for the website
azworkspace-asks-any-host = any host
azworkspace-asks-program = { $name } { $version }, { $digest }
azworkspace-asks-database-dialect = Texts are read as { $name }
azworkspace-asks-value-fixed = Value { $slot } is always { $value }
azworkspace-asks-value-set = Value { $slot } is { $claim } of the visitor
azworkspace-asks-value-check = Value { $slot } must be { $claim } of the visitor
azworkspace-asks-value-free = The visitor chooses: { $slots }
azworkspace-asks-command = Command: { $command }
azworkspace-asks-memory = Memory: { $mb } MB
azworkspace-asks-body = Uploads of up to { $mb } MB
azworkspace-asks-request-seconds = Answers take up to { $count } seconds
azworkspace-asks-cache = Cache of up to { $mb } MB
azworkspace-asks-port = Port { $port } of the server
azworkspace-asks-job = Job { $name }, { $when }, up to { $count } seconds: { $command }
azworkspace-asks-browser-app = App in the visitor's browser
azworkspace-asks-storage-server = { $name } at { $path }, up to { $mb } MB
azworkspace-asks-storage-browser = In the browser of the visitor, { $mb ->
    [0] no limit
   *[other] up to { $mb } MB
}
azworkspace-asks-database-write = { $name }: writes
azworkspace-asks-database-text = { $name }: SQL text of the app
azworkspace-asks-database-handles = { $name }: listed statements only
azworkspace-asks-concurrency = Requests at once: { $count }
azworkspace-asks-database-rows = { $name }: up to { $count } rows an answer
azworkspace-asks-database-rate = { $name }: up to { $count } statements in 10 seconds
azworkspace-asks-database-running = { $name }: up to { $count } statements at once
azworkspace-asks-database-connections = { $name }: up to { $count } connections a visitor
azworkspace-asks-database-session = { $name }: sessions of up to { $count } seconds
azworkspace-asks-database-cache = { $name }: cache of up to { $count } MB
azworkspace-asks-out-load = Loads from and sends to { $host }
azworkspace-asks-out-script = Runs scripts from { $host }
azworkspace-asks-out-form = Sends forms to { $host }
azworkspace-asks-out-redirect = Sends visitors to { $host }
azworkspace-asks-secret-file = { $path } looks like a secret file
azworkspace-asks-stored-files = Everyone may read the stored files { $name } at { $path }
azworkspace-asks-read-by = Pages on { $host } may read its answers
azworkspace-asks-writes = Writes
azworkspace-asks-reads = Reads
azworkspace-asks-tables = Tables: { $tables }
azworkspace-asks-columns = Columns: { $columns }
azworkspace-asks-all-columns = Columns: all
azworkspace-asks-no-texts = The text of the statements was not sent.
azworkspace-asks-show-all = Show all
azworkspace-asks-more = { $count } more
azworkspace-pages-add = Add website
azworkspace-pages-empty = No website yet
azworkspace-pages-beside = Also on your servers
azworkspace-pages-visit = Visit
azworkspace-networks-apps-alone = In { $count } networks: runs its apps alone
azworkspace-pages-none-open = Choose website
azworkspace-pages-served-by-link = Via share link
azworkspace-pages-no-address-short = No address yet
azworkspace-pages-detail-mode = Hosting
azworkspace-pages-address-title = Address
azworkspace-pages-address-none = No address yet
azworkspace-pages-address-set = Set address
azworkspace-pages-address-change = Change address
azworkspace-pages-vms-title = Web servers
azworkspace-pages-vms-none = No web server yet. Add one under Web servers.
azworkspace-pages-dns-title = DNS records for { $zone }
azworkspace-pages-dns-title-none = DNS records
azworkspace-pages-dns-none = Set an address and choose a web server first.
azworkspace-pages-dns-copy = Copy DNS records
azworkspace-pages-link-title = Share link
azworkspace-pages-link-none = No share link yet.
azworkspace-pages-link-add = Paste share link
azworkspace-pages-link-new = Paste new link
azworkspace-pages-link-remove = Remove link
azworkspace-pages-link-tail = Key ends in { $tail }
azworkspace-pages-link-store = Stored at { $store }
azworkspace-pages-link-from = Added { $date }
azworkspace-pages-link-field = Share link
azworkspace-pages-link-placeholder = https://
azworkspace-pages-link-note = Anyone with the link can open the website.
azworkspace-pages-link-go = Use this link
azworkspace-pages-versions-title = Versions
azworkspace-pages-versions-none = No version yet
azworkspace-pages-version-day = { $label }, { $date }
azworkspace-pages-version-live = Live
azworkspace-pages-versions-roll-back = Roll back
azworkspace-pages-versions-all = All versions
azworkspace-pages-make-live = Make live
azworkspace-pages-rename = Rename
azworkspace-pages-pause = Pause
azworkspace-pages-go-on = Go on
azworkspace-pages-state-paused = Paused
azworkspace-pages-state-paused-partly = Paused on { $count } of { $all } servers
azworkspace-pages-remove = Remove
azworkspace-pages-sheet-page = Website
azworkspace-pages-sheet-add = Add website
azworkspace-pages-sheet-rename = Rename website
azworkspace-pages-sheet-address = Website address
azworkspace-pages-sheet-link = Share link
azworkspace-pages-sheet-versions = Versions
azworkspace-pages-sheet-remove = Remove website
azworkspace-pages-file = File
azworkspace-pages-file-placeholder = Site.sdt
azworkspace-pages-name = Name
azworkspace-pages-name-opt = Name (optional)
azworkspace-pages-name-placeholder = Company site
azworkspace-pages-address = Address
azworkspace-pages-address-placeholder = www.example.org
azworkspace-pages-pick-vms = Web servers
azworkspace-pages-add-go = Add website
azworkspace-pages-rename-go = Rename
azworkspace-pages-address-go = Save address
azworkspace-pages-remove-title = Remove { $name }?
azworkspace-pages-remove-lead = Removes the website from the list. The file stays in the folder.
azworkspace-pages-remove-go = Remove website
azworkspace-pages-address-old = { $host } still answers on your servers. In a terminal: { $command }
azworkspace-pages-remove-lead-served = Takes { $host } off your servers and out of the list. The address stops answering. The file stays in the folder.
azworkspace-pages-remove-offline = Take offline
azworkspace-pages-remove-list = Only remove from list
azworkspace-pages-remove-list-note = Only remove from list: your servers still show the website, and a new database password does not reach it.
azworkspace-pages-vm-add = Add web server
azworkspace-pages-vms-empty = No web server yet
azworkspace-pages-vm-open = Open
azworkspace-pages-vm-serves = { $count ->
    [0] Serves no website
    [one] Serves one website
   *[other] Serves { $count } websites
}
azworkspace-pages-vm-version = Version { $version }
azworkspace-pages-vm-no-version = Not installed yet
azworkspace-pages-links-empty = No shared website yet.
## Mail: Sending, port 25 and the ticket (ws_port25.rs, port25_ticket.rs)
azworkspace-view-sending = Sending
azworkspace-busy-port25 = Checking port 25 of your server
azworkspace-busy-port25-key = Looking for saved key
azworkspace-busy-port25-send = Sending ticket
azworkspace-port25-title = Can this server send mail?
azworkspace-port25-not-looked = Not checked yet
azworkspace-port25-which = Where does your server run?
azworkspace-port25-change = Another provider
azworkspace-port25-asks = The provider asks for:
azworkspace-port25-unconfirmed = Some of this is not confirmed on the page of the provider. Check it there.
azworkspace-port25-open-support = Open support page of { $provider }
azworkspace-port25-ticket-title = Ticket text
azworkspace-port25-ticket-english = The ticket is in English.
azworkspace-port25-copy = Copy ticket
azworkspace-port25-send-for-me = Send ticket
azworkspace-port25-purpose = Server purpose (in English)
azworkspace-port25-purpose-placeholder = Small business mail server
azworkspace-port25-contact = Your first and last name
azworkspace-port25-contact-placeholder = Ada Lovelace
azworkspace-port25-volume = Messages per day
azworkspace-port25-volume-placeholder = 200
azworkspace-port25-filed = Mark as sent
azworkspace-port25-not-filed = Not filed after all
azworkspace-port25-waiting = You filed the ticket { $ago }. Azlin looks again every four hours.
azworkspace-port25-gave-up = You filed the ticket { $ago }. Port 25 is still shut. Ask your provider what happened, or send the mail through a relay.
azworkspace-port25-sent-no-number = The app sent a ticket { $ago }. The provider gave no number.
azworkspace-port25-sent-number = The app sent ticket { $id } { $ago }.
azworkspace-port25-filed-now = Noted. Azlin looks again in four hours.
azworkspace-port25-copied = The ticket is copied.
azworkspace-port25-no-ticket = There is no ticket text for this provider.
azworkspace-port25-needs-server = Add a mail server first.
azworkspace-port25-needs-domain = Add a domain first.
azworkspace-port25-failed = Port 25 could not be checked. Check that the server runs, then try again.
azworkspace-port25-not-saved = Azlin could not save this page in the workspace folder. It will ask again next time.
azworkspace-port25-line-shut = Your server can receive mail, but cannot send yet. Open the Sending tab.
azworkspace-port25-line-waiting = Your server cannot send yet. The ticket is filed. Azlin looks again every four hours.
azworkspace-port25-line-gave-up = Your server still cannot send mail. The ticket was filed 30 days ago.
azworkspace-port25-send-title = Send ticket
azworkspace-port25-send-heading = Send ticket to { $provider }
azworkspace-port25-preview-intro = Azlin sends this to { $provider }.
azworkspace-port25-key-from-ticket = It uses the key you saved for tickets.
azworkspace-port25-key-from-order = It uses the key you saved for ordering servers.
azworkspace-port25-key-scope = Needed permission: { $scope }
azworkspace-port25-key-wider = This is more than ordering servers needs. Create a key only for this, or use the support page.
azworkspace-port25-send-again-warning = You already sent a ticket to this provider. Sending now opens a second one.
azworkspace-port25-send-now = Send now
azworkspace-port25-send-another = Send another ticket
azworkspace-port25-other-key = Use another key
azworkspace-port25-forget-key = Forget key
azworkspace-port25-send-done = The ticket is sent. Its number is { $id }.
azworkspace-port25-send-done-no-number = The ticket is sent. The provider gave no number.
azworkspace-port25-send-done-note = The provider answers by email. Azlin tests port 25 again in four hours.
azworkspace-port25-key-intro = Sending the ticket needs a key at { $provider }.
azworkspace-port25-key-token = Key
azworkspace-port25-key-token-placeholder = Paste key
azworkspace-port25-key-ovh-app = Application key
azworkspace-port25-key-ovh-app-placeholder = Paste application key
azworkspace-port25-key-ovh-secret = Application secret
azworkspace-port25-key-ovh-secret-placeholder = Paste application secret
azworkspace-port25-key-ovh-consumer = Consumer key
azworkspace-port25-key-ovh-consumer-placeholder = Paste consumer key
azworkspace-port25-key-ovh-region = Region
azworkspace-port25-key-ovh-region-placeholder = eu
azworkspace-port25-key-save = Save key
azworkspace-port25-key-saved = The key is saved.
azworkspace-port25-key-forgotten = The key is removed.
azworkspace-port25-key-missing = No key is saved for { $provider }.
azworkspace-port25-key-linode = In the Cloud Manager of Linode, open your profile and then API Tokens. Create a token with the permission Account: Read/Write.
azworkspace-port25-key-vultr = In the customer portal of Vultr, open Account and then API. Copy the key. If you limited the key to some addresses, allow this computer too.
azworkspace-port25-key-ovh = At OVHcloud, make an application and a consumer key with the right to open tickets. You get an application key, an application secret and a consumer key.
azworkspace-port25-key-keyring = The keychain could not read or save the { $provider } key. Nothing was changed.
azworkspace-port25-key-unreadable = The key saved for { $provider } cannot be read. Forget it and paste the key again.
azworkspace-port25-key-wrong = This key does not fit { $provider }. Message not sent.
azworkspace-port25-send-none = { $provider } takes no tickets from here. Copy the text and send it on the support page.
azworkspace-port25-send-cut-subject = The subject was shortened to { $max } characters.
azworkspace-port25-send-cut-text = The text was shortened to { $max } characters.
azworkspace-port25-send-refused = The address of { $provider } is not a secure address. Message not sent.
azworkspace-port25-send-not-sent = Azlin could not reach { $provider }. Message not sent.
azworkspace-port25-send-lost = The answer of { $provider } did not come back. The ticket may have arrived. Look at your tickets at { $provider } before you send it again.
azworkspace-port25-send-err-key = { $provider } did not accept the key (status { $status }). Check the key and paste it again.
azworkspace-port25-send-err-permission = { $provider } says the key may not open tickets (status { $status }). The key needs this permission: { $scope }
azworkspace-port25-send-err-rate = { $provider } asks you to wait. Try again in { $seconds } seconds.
azworkspace-port25-send-err-maybe = { $provider } had a problem on its side (status { $status }). The ticket may have arrived. Look at your tickets at { $provider } before you send it again.
azworkspace-port25-send-err-other = { $provider } did not take the ticket (status { $status }): { $message }

## Get a server

azworkspace-vmp-tab = Order server
azworkspace-vmp-role-lead = Purpose
azworkspace-vmp-list-title = Providers for { $role }
azworkspace-vmp-light-help = What does this light mean?
azworkspace-vmp-light-title = About this light
azworkspace-vmp-light-none = No provider notes available yet.
azworkspace-vmp-light-unsure = (not sure)
azworkspace-vmp-way-api = Order in Azlin
azworkspace-vmp-way-guided = Order at provider
azworkspace-vmp-way-facts = To compare only
azworkspace-vmp-from = From { $price } { $currency } per month
azworkspace-vmp-see-offers = Show offers
azworkspace-vmp-guided-open = Start
azworkspace-vmp-offers-title = Offers at { $provider }
azworkspace-vmp-size = { $cpus } CPU, { $ram } GB memory, { $disk } GB disk
azworkspace-vmp-price-month = { $price } { $currency } per month
azworkspace-vmp-badge-cheapest = Cheapest
azworkspace-vmp-badge-recommended = Recommended
azworkspace-vmp-badge-no-mail = Cannot send mail
azworkspace-vmp-choose = Choose
azworkspace-vmp-token-kept = The token is in the keychain of this computer.
azworkspace-vmp-token-session = The token is kept until you close Azlin. The keychain did not accept it.
azworkspace-vmp-forget-token = Forget token
azworkspace-vmp-reload = Read again
azworkspace-vmp-hide-out = Hide what is out of stock
azworkspace-vmp-europe = Europe only
azworkspace-vmp-sort-cheapest = Cheapest first
azworkspace-vmp-sort-place = By location
azworkspace-vmp-no-offers = No matching offers. Adjust the filters.
azworkspace-vmp-hidden = Offers not shown: { $count }.
azworkspace-vmp-back = Back to providers
azworkspace-vmp-token-title = Token for { $provider }
azworkspace-vmp-token-label = Token
azworkspace-vmp-token-placeholder = Paste token
azworkspace-vmp-token-go = Save token
azworkspace-vmp-token-forgotten = The token for { $provider } was removed from this computer. At { $provider } it still works until you delete it there.
azworkspace-vmp-token-read-only = This token for { $provider } can only read. Create one that can read and write.
azworkspace-vmp-no-token = There is no token for { $provider }. Paste one first.
azworkspace-vmp-confirm-title = Confirm order
azworkspace-vmp-confirm-delete = Deleting the server at your provider ends the bill.
azworkspace-vmp-caps = Limits: { $one } { $currency } for one server, { $all } { $currency } for all servers Azlin orders.
azworkspace-vmp-label-provider = Provider
azworkspace-vmp-label-place = Location
azworkspace-vmp-label-size = Size
azworkspace-vmp-label-system = System
azworkspace-vmp-label-price = Price
azworkspace-vmp-offer-gone = This offer is no longer in the list. No order was placed.
azworkspace-vmp-orders-title = Orders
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
azworkspace-vmp-following = Waiting for the server. This takes a few minutes.
azworkspace-vmp-look-again = Check again
azworkspace-vmp-dismiss = Close order
azworkspace-vmp-dismiss-note = Press this only after you looked at your account and there is no server.
azworkspace-vmp-dismissed = The order was closed.
azworkspace-vmp-dismiss-none = This order has a server. It cannot be closed here.
azworkspace-vmp-set-up = Set up server
azworkspace-vmp-end = Delete server
azworkspace-vmp-ending = Deleting server
azworkspace-vmp-busy-end = Ending server
azworkspace-vmp-end-none = This server is not there any more.
azworkspace-vmp-end-on-it = On this server
azworkspace-vmp-end-price = It costs { $price } { $currency } a month. { $provider } may still bill the month that has begun.
azworkspace-vmp-end-type = Type { $name } to confirm.
azworkspace-vmp-end-name = Server name
azworkspace-vmp-end-name-placeholder = Type name
azworkspace-vmp-end-go = Delete server
azworkspace-vmp-end-console = Open { $provider }
azworkspace-vmp-end-gone = Confirm deletion
azworkspace-vmp-end-not-allowed = Only administrators of the workspace can delete servers.
azworkspace-vm-end-mismatch = { $name } has changed since this opened. Nothing was deleted. Open it again.
azworkspace-vm-end-not-known = { $provider } knows no server { $name } with the token that is kept here. It may belong to another project or account and still cost money. Look at { $provider }.
azworkspace-vmp-ended = { $name } is deleted. { $provider } no longer bills it.
azworkspace-vmp-end-failed = { $provider } did not delete { $name }: { $why } Try again.
azworkspace-vm-on-mail = { $count ->
    [one] The mail of { $domains }, with one mailbox
   *[other] The mail of { $domains }, with { $count } mailboxes
}
azworkspace-vm-on-pages = Only this server serves { $pages }
azworkspace-vm-on-pages-shared = Other servers go on serving { $pages }
azworkspace-vm-on-runner = Runs builds and tests
azworkspace-vm-ended-names = The server is ended. These names still point to it: { $names }. Change them where your domain is managed.
azworkspace-vmp-cancel-at = Cancel at { $provider }…
azworkspace-vmp-open-server = Open server
azworkspace-vmp-no-key = Azlin has no key for the new server. Choose the offer again.
azworkspace-vmp-no-address = The provider has not reported the address of the server yet. Check again in a minute.
azworkspace-vmp-ssh-late = { $name } is up, but its SSH port does not answer yet. The setup tries again by itself.
azworkspace-vmp-server-added = { $name } is among your servers now. Check its host key to go on.
azworkspace-vmp-price-changed = The price changed to { $price } { $currency } a month. No order was placed. Read the new offer and confirm again.
azworkspace-vmp-not-allowed = Only workspace administrators can order servers.
azworkspace-vmp-plan-unknown = Azlin does not know this plan. Page not opened.
azworkspace-vmp-address-empty = Paste the address of the server first.
azworkspace-vmp-guided-title = { $provider }: order on its page
azworkspace-vmp-guided-step-place = 1. Choose location
azworkspace-vmp-guided-step-key = 2. Copy public key
azworkspace-vmp-guided-key-wait = Creating key
azworkspace-vmp-guided-step-order = 3. Order on provider page
azworkspace-vmp-guided-key-paste = Paste the public key into the SSH key field.
azworkspace-vmp-guided-step-address = 4. Paste address
azworkspace-vmp-guided-step-watch = 5. Watch stock (optional)
azworkspace-vmp-watch-info = Checks the order page every five minutes while this page is open.
azworkspace-vmp-watch = Watch stock
azworkspace-vmp-copy-key = Copy key
azworkspace-vmp-open-shop = Open order page
azworkspace-vmp-address-label = Server address
azworkspace-vmp-address-placeholder = for example 203.0.113.7
azworkspace-vmp-address-go = Add server
azworkspace-vmp-busy-open = Reading offers
azworkspace-vmp-busy-token = Checking token
azworkspace-vmp-busy-key = Creating key for server
azworkspace-vmp-busy-order = Sending order
azworkspace-vmp-busy-look = Checking your orders
azworkspace-vmp-busy-watch = Checking order page
azworkspace-vmp-busy-forget = Removing token

## Mail: outgoing mail through a relay and the reputation of the server (ws_mail_relay.rs, ws_mail_reputation.rs)

# Mail: the relay of a domain ("Outgoing mail"), on the Sending tab
azworkspace-relay-title = Outgoing mail of { $domain }
azworkspace-relay-direct = Your server sends the mail of this domain directly.
azworkspace-relay-setup = Set up relay
azworkspace-relay-through = The mail of this domain goes through { $name }: { $host }, port { $port }.
azworkspace-relay-copy-include = Copy { $include }
azworkspace-relay-include-copied = Copied. Add it to the SPF record of the domain.
azworkspace-relay-no-include = This relay needs no change in your SPF record.
azworkspace-relay-test = Test relay
azworkspace-relay-change = Change relay
azworkspace-relay-off = Send directly again
azworkspace-relay-need-server = Set up the mail server first. The relay is set on that server.
azworkspace-relay-busy-test = Testing relay
azworkspace-relay-busy-on = Testing relay
azworkspace-relay-busy-off = Switching back to direct sending
azworkspace-relay-on = The mail of { $domain } now goes through the relay.
azworkspace-relay-direct-again = The mail of { $domain } is sent directly again. The key of the relay is removed from this computer.
azworkspace-relay-direct-again-keyring = The mail of { $domain } is sent directly again. The key of the relay could not be removed from the keychain of this computer.
azworkspace-relay-not-saved = The relay is on at your server. Azlin could not save the setting in the workspace folder.
azworkspace-relay-secret-missing = The key of the relay of { $domain } is not in the keychain of this computer. Choose “Change relay” and paste it again.
azworkspace-relay-pick-first = Choose a relay first.
azworkspace-relay-sheet-title = Set up relay
azworkspace-relay-form-heading = Relay for { $domain }
azworkspace-relay-steps = Sign up at the relay, then paste the login here.
azworkspace-relay-which = Which relay?
azworkspace-relay-own = My own relay
azworkspace-relay-get-own = Ask the people who run your relay for the host, the port, the user name and the key or password.
azworkspace-relay-unverified = Not everything about { $name } was checked against its own pages: { $what }. Compare it with the page of the service.
azworkspace-relay-fact-host = host
azworkspace-relay-fact-ports = ports
azworkspace-relay-fact-login = sign-in
azworkspace-relay-fact-regions = regions
azworkspace-relay-fact-spf = SPF record
azworkspace-relay-fact-other = other settings
azworkspace-relay-signup = Sign up at { $name }
azworkspace-relay-docs = SMTP page of { $name }
azworkspace-relay-region = Region
azworkspace-relay-port = Port
azworkspace-relay-port-tls = { $port } (TLS)
azworkspace-relay-port-starttls = { $port } (STARTTLS)
azworkspace-relay-user = User name
azworkspace-relay-user-placeholder = Copy from relay
azworkspace-relay-user-fixed = The user name is always { $user }.
azworkspace-relay-host = Relay host
azworkspace-relay-host-placeholder = smtp.example.net
azworkspace-relay-secret = Key or password
azworkspace-relay-secret-placeholder = Paste key or password
azworkspace-relay-switch-on = Switch on
azworkspace-relay-plan-unsafe = Unsafe relay configuration value rejected; no changes saved.
azworkspace-relay-apply-failed = Your server did not accept the relay setting: { $detail }
azworkspace-port25-use-relay = Use relay instead

# Mail: the Reputation tab
azworkspace-view-reputation = Deliverability
azworkspace-busy-reputation = Checking deliverability
azworkspace-rep-title = Deliverability of { $domain }
azworkspace-rep-not-looked = Not checked yet
azworkspace-rep-need-server = Set up your mail server first; reputation checks run from it.
azworkspace-rep-look-failed = Your server could not be asked for the block lists and the delivery rates.
azworkspace-rep-relay-note = This domain sends through a relay. The relay's addresses count.
azworkspace-rep-no-ip = Azlin does not know your server's public IP yet, so reverse DNS and block list checks were skipped.
azworkspace-rep-dmarc-skipped = { $count ->
    [one] One unreadable report was skipped.
   *[other] { $count } unreadable reports were skipped.
}
azworkspace-rep-fix-dns = Open DNS records
azworkspace-rep-open-list = Open { $list }
azworkspace-rep-cards-title = Ratings by large providers
azworkspace-rep-card-open = Open { $title }

# ---- the copy to the drive: what the user gives, the four steps ----
azworkspace-drive-title = Mail backup to your drive
azworkspace-drive-info = The server needs the bucket, the region and the public key of the drive.
azworkspace-drive-enter = Enter details
azworkspace-drive-summary = Bucket { $bucket }, region { $region }, key { $key }.
azworkspace-drive-run = Set up backup
azworkspace-drive-run-again = Run again
azworkspace-drive-change = Change
azworkspace-drive-remove = Remove
azworkspace-drive-open-names = Open DNS records
azworkspace-drive-waiting = Not all DNS records of your domain are visible yet. Add them, then run the steps again.
azworkspace-drive-not-allowed = Only admins and owners of the workspace may set up the backup.
azworkspace-busy-drive = Setting up mail backup
azworkspace-drive-done = The mail backup is set up on the server.
azworkspace-drive-wait-names = The steps stopped before the DNS records. Add them, then run the steps again.
azworkspace-drive-saved = Saved. Press “Set up backup” to run the steps.
azworkspace-drive-removed = The inputs are removed. What the server has stays there.
azworkspace-drive-needs-mail = Install the mail on the server first.
azworkspace-drive-needs-storage = Choose a drive first. The Settings page asks where your mail is kept.
azworkspace-drive-needs-key = The public key of the drive is missing. Paste it into the form.
azworkspace-drive-drop-bad = { $why ->
    [empty] Paste the drive's public key first.
    [too-big] The text is too long to be a key.
    [not-json] The text is not a key. Paste the record that the drive shows.
    [other-drive] This key belongs to another drive.
   *[other] The text holds no key.
}
azworkspace-drive-list-bad = The list of programs cannot be read.
azworkspace-drive-list-unpublished = The list of programs has files of a local build only. Update the app.
azworkspace-drive-folder-bad = The folder is not a valid path.
azworkspace-drive-folder-missing = The folder { $folder } does not exist on this computer.
azworkspace-drive-names-none = Your domain has no DNS records for mail yet. Install the mail server first.
azworkspace-drive-sheet-form = Backup details
azworkspace-drive-sheet-remove = Remove details
azworkspace-drive-bucket = Bucket
azworkspace-drive-bucket-placeholder = for example mail-drops
azworkspace-drive-region = Region
azworkspace-drive-region-placeholder = auto
azworkspace-drive-key = Public key of drive
azworkspace-drive-key-placeholder = Paste key or text of drop.json
azworkspace-drive-key-kept = A key is saved ({ $key }). Leave this empty to keep it.
azworkspace-drive-folder = Drive folder on this computer (optional)
azworkspace-drive-folder-placeholder = for example /home/anna/AzDrive/team
azworkspace-drive-save = Save
azworkspace-drive-remove-lead = Removes the bucket, the region, the key and the folder from the app. The server keeps what it has.
azworkspace-drive-remove-go = Remove

# ---- the upload key of the mail server (ws_drive_key.rs) ----
azworkspace-drive-done-no-key = The steps are done. The upload key is still missing.
azworkspace-busy-drive-key = Changing upload key
azworkspace-drive-key-missing = Upload key missing
azworkspace-drive-key-add = Add upload key
azworkspace-drive-key-there = Upload key ending in { $key }, added { $ago }.
azworkspace-drive-key-change = Change key
azworkspace-drive-key-take = Remove key
azworkspace-drive-sheet-upload-key = Upload key for server
azworkspace-drive-sheet-take-key = Remove upload key
azworkspace-drive-key-rights = Copy rights
azworkspace-drive-key-rights-copied = The rights were copied.
azworkspace-drive-key-id = Key ID
azworkspace-drive-key-id-placeholder = Paste key ID
azworkspace-drive-key-secret = Secret key
azworkspace-drive-key-secret-placeholder = Paste secret key
azworkspace-drive-key-go = Add to server
azworkspace-drive-key-given = The upload key works. The mail backup is running.
azworkspace-drive-key-changed = The new upload key works. Delete the key ending in { $key } at your storage.
azworkspace-drive-key-taken = The copy has stopped. Delete the key ending in { $key } at your storage.
azworkspace-drive-key-take-lead = The mail backup stops. The mail stays on the server and in the storage.
azworkspace-drive-key-end-it = Then delete the key ending in { $key } at your storage.
azworkspace-drive-key-bad = { $field ->
    [id] The key ID is empty or has a character it cannot have.
    [secret] The secret key is empty or has a character it cannot have.
   *[other] The key is not valid.
}
azworkspace-drive-key-no-link = Run the steps of the copy first.
azworkspace-drive-key-no-seal = The server cannot store the key encrypted. It needs systemd 250 or later.
azworkspace-drive-key-not-loaded = The backup program did not start with the key.
azworkspace-drive-key-failed = The server did not take the key (code { $code }).
azworkspace-drive-key-denied = The storage refused the key.
azworkspace-drive-key-ended = The upload key has run out.
azworkspace-drive-key-wide = This key can do more than add mail copies, so the server does not keep it. Delete it at your storage.
azworkspace-drive-key-old-program = The backup program on the server is too old. Run the steps again.
azworkspace-drive-key-stuck = The server did not take the change. Check the server, then add the key again.
azworkspace-drive-key-busy = The server is still busy with the change before this one. Try again in a minute.
azworkspace-drive-key-not-running = The storage takes the key, but the backup program does not keep running. The key was not kept.
azworkspace-drive-key-still-running = The backup program did not stop. Restart the server.

# ---- a mailbox brought back from the storage (ws_mail_back.rs) ----
azworkspace-back-ask = Bring mail back
azworkspace-back-sheet = Bring mail back
azworkspace-back-mailbox-first = A deleted mailbox has to be made again first, under Mailboxes.
azworkspace-back-go = Restore
azworkspace-busy-back-start = Opening drive
azworkspace-busy-back = { $done } of { $total } messages
azworkspace-back-done = { $count ->
    [one] One message is in the mailbox { $address } again.
   *[other] { $count } messages are in the mailbox { $address } again.
}
azworkspace-back-some = { $count ->
    [one] One message could not be put into { $address }. Try again.
   *[other] { $count } messages could not be put into { $address }. Try again.
}
azworkspace-back-nothing = The storage has no copies of this mailbox.
azworkspace-team-mail-not-told = AzMail does not know the mailboxes of your team yet.
azworkspace-team-mail-tell = Send mailboxes to AzMail
azworkspace-team-mail-told = AzMail knows the mailboxes of { $domain }.
azworkspace-team-mail-others = The drive names mailboxes that this workspace does not know ({ $count }). AzMail forgets them when you give it yours.
azworkspace-back-sign-in = Open the drive in AzDrive on this computer first.
azworkspace-back-no-key = This computer has no key for the drive. Open the drive in AzDrive first.
azworkspace-back-keyring = The keychain of this computer did not answer.
azworkspace-back-storage = The storage gave an answer that cannot be read.
azworkspace-back-no-rule = The server does not copy this mailbox. Run the steps of the copy again.
azworkspace-back-password = The server has no password for this mailbox. Create one under Mailboxes.
azworkspace-back-quota = The mail server takes no more messages for now. Try again in an hour.
azworkspace-back-not-started = The mail is back, but the backup program did not start again. Press Check now.
azworkspace-back-failed = The server did not take the mail (code { $code }).

# ---- deleting an empty group ----
azworkspace-groups-delete = Delete
azworkspace-groups-sheet-delete = Delete group
azworkspace-groups-delete-title = Delete { $name }?
azworkspace-groups-delete-lead = The group is empty. To keep it and stop new members, archive it instead.
azworkspace-groups-delete-warning = A deleted group cannot be brought back.
azworkspace-groups-delete-go = Delete group
azworkspace-groups-deleted = { $name } was deleted

# ---- the folder of the signed files ----
azworkspace-publish-folder = Folder: { $folder }
azworkspace-publish-no-folder = Your drive has no folder yet. Set one under Mail > Backup.
azworkspace-publish-give-folder = Select folder
azworkspace-publish-needs-folder = Select your drive folder first.
azworkspace-runners-publish-failed = The settings could not be written to { $folder }. Reason: { $why }.
azworkspace-runners-publish-folder-missing = The folder { $folder } is not there.

# ---- guests in groups (ws_groups_ui.rs) ----
azworkspace-groups-guests-title = Guests in groups
azworkspace-groups-guests-switch = Guests count for the groups above their project
azworkspace-groups-guests-on = A guest of a project is also in the team and the department that hold it, as every other person is.
azworkspace-groups-guests-off = A guest is only in the groups it was put into, and in none above them.
azworkspace-groups-guests-owner-only = Only owners of the workspace may change this.
azworkspace-groups-guests-set-up = A guest now counts for the groups above its project.
azworkspace-groups-guests-set-stay = A guest now stays in the groups it was put into.

## The upgrade of the mail server (the card and the sheet on the Versions tab)
azworkspace-upgrade-card-title = Upgrade mail server
azworkspace-upgrade-card-available = { $newest } is available
azworkspace-upgrade-card-open = Upgrade…
azworkspace-upgrade-card-none = Everything is up to date.
azworkspace-upgrade-card-unknown = The server's version is unknown.
azworkspace-upgrade-card-look = Check server
azworkspace-upgrade-card-running = An upgrade is running.
azworkspace-upgrade-card-show = Show steps
azworkspace-upgrade-card-pending = An upgrade was begun here and may not be finished.
azworkspace-upgrade-title = Upgrade mail server
azworkspace-upgrade-looking = Checking the server without making changes.
azworkspace-upgrade-list-lead = Found on server
azworkspace-upgrade-row-answers = Server answers
azworkspace-upgrade-row-from = The mail server runs { $release }.
azworkspace-upgrade-row-to = The new version is { $release }.
azworkspace-upgrade-row-no-newest = Azlin has no newer checked version for this server.
azworkspace-upgrade-row-space = There is room for the copies. They need { $need_mb } MB. { $free_mb } MB are free.
azworkspace-upgrade-row-backup = The copy is made in { $path }.
azworkspace-upgrade-row-hold = Port 25 is closed in the firewall ({ $firewall }) while the data is copied. Senders try again later.
azworkspace-upgrade-row-hold-none = No firewall was found. The server is stopped while the data is copied. Senders try again later.
azworkspace-upgrade-row-clean = No earlier upgrade is waiting.
azworkspace-upgrade-continue = Continue
azworkspace-upgrade-found = An upgrade from { $from } to { $to } was begun and not finished.
azworkspace-upgrade-stage-held = Port 25 was closed.
azworkspace-upgrade-stage-stopped = The mail server was stopped.
azworkspace-upgrade-stage-backed-up = Your mail and settings were copied.
azworkspace-upgrade-stage-replaced = The new version was installed.
azworkspace-upgrade-stage-started = The new version was started.
azworkspace-upgrade-stage-rolling-back = Rollback started
azworkspace-upgrade-resume = Continue upgrade
azworkspace-upgrade-back = Roll back…
azworkspace-upgrade-confirm-title = Upgrade { $from } to { $to }
azworkspace-upgrade-change-version = The mail server goes from { $from } to { $to }.
azworkspace-upgrade-change-pause = Incoming mail waits for a while. Senders try again later.
azworkspace-upgrade-change-backup = Your mail and settings are copied first to { $path }. The copy stays there.
azworkspace-upgrade-change-rollback = If a step fails, Azlin puts { $from } back by itself, with your mail as it was.
azworkspace-upgrade-change-stays = The new version has run already. If a check fails, it stays, and you decide.
azworkspace-upgrade-change-once = Azlin does not try again by itself. You decide what happens next.
azworkspace-upgrade-notes-first = The notes of this version ask you to read them first.
azworkspace-upgrade-tick = I read the notes
azworkspace-upgrade-tick-first = Tick “I read the notes” first.
azworkspace-upgrade-go = Upgrade now
azworkspace-upgrade-cancel = Cancel
azworkspace-upgrade-resume-title = Continue upgrade to { $to }
azworkspace-upgrade-change-resume = Azlin does the steps that are left. If mail came in since the copy, it copies once more.
azworkspace-upgrade-change-resume-back = Azlin finishes the rollback to { $from }.
azworkspace-upgrade-resume-go = Continue upgrade
azworkspace-upgrade-back-title = Roll back to { $from }
azworkspace-upgrade-change-back = Azlin puts { $from } back.
azworkspace-upgrade-change-back-data = If the new version was already installed, your mail is restored from the backup. Mail that came in since then is only in the folder that is moved aside. Nothing is deleted.
azworkspace-upgrade-change-back-open = Port 25 is opened again.
azworkspace-upgrade-back-go = Roll back
azworkspace-upgrade-went-back = The old version { $version } runs again, with your mail as it was.
azworkspace-upgrade-running-note = Keep the app open. Incoming mail waits at the senders.
azworkspace-upgrade-hide = Hide
azworkspace-upgrade-nothing-changed = No server changes were applied.
azworkspace-upgrade-look-again = Check again
azworkspace-upgrade-lost-note = Connection lost during the upgrade. The server may still be finishing: inspect it directly.
azworkspace-upgrade-look-server = Check server
azworkspace-upgrade-no-key = This server has no key yet.
azworkspace-upgrade-busy-look = Checking server
azworkspace-upgrade-busy-run = Upgrading mail server

## The move of the DNS to Cloudflare (the card on the names page and the sheet over it)
azworkspace-move-title = Move DNS to Cloudflare
azworkspace-move-domain = Domain: { $domain }
azworkspace-move-stepline = Step { $n } of { $total }: { $name }
azworkspace-move-step-lines = Copy DNS records
azworkspace-move-step-servers = Change name servers
azworkspace-move-step-wait = Wait for DNS
azworkspace-move-step-check = Check DNS records
azworkspace-move-opening = Reading what was saved.
azworkspace-move-starting = Checking the token, adding the domain and reading the old DNS records. This takes a minute.
azworkspace-move-copying = Adding the DNS records at Cloudflare
azworkspace-move-does-title = What happens
azworkspace-move-does-info = Cloudflare answers DNS for { $domain }. The domain stays at its registrar. Only the name servers change.
azworkspace-move-does-zone = Adds the domain { $domain } at Cloudflare. Nothing changes for visitors yet.
azworkspace-move-does-read = Reads the DNS records of { $domain } from the old name servers and compares them with Cloudflare.
azworkspace-move-does-copy = Adds the missing DNS records at Cloudflare. You see them first.
azworkspace-move-key-where = Create a token at Cloudflare under My Profile, API Tokens. Permissions: Zone Edit, DNS Edit, Account Settings Read.
azworkspace-move-key = Cloudflare token
azworkspace-move-key-placeholder = Paste token
azworkspace-move-key-kept = The Cloudflare token is in this device's keychain.
azworkspace-move-key-lost = The token is no longer in the keychain. Paste it again.
azworkspace-move-key-save = Save token
azworkspace-move-key-needed = Paste the Cloudflare token first.
azworkspace-move-key-keyring = The keychain of this device did not save or read the token.
azworkspace-move-token-denied = Cloudflare did not accept the token (code { $code }). It needs the permissions Zone Edit, DNS Edit and Account Settings Read.
azworkspace-move-start = Add to Cloudflare
azworkspace-move-accounts-lead = Cloudflare account
azworkspace-move-no-account = The token has no access to a Cloudflare account. Create one that may read the account.
azworkspace-move-no-domain = This domain is not in the workspace.
azworkspace-move-scan-found = DNS records at the old name servers: { $found }. Not readable: { $unreadable }. Without an answer: { $failed }.
azworkspace-move-counts = Copied: { $copied }. To copy: { $tocopy }. Different at Cloudflare: { $different }. Cannot be copied: { $cannot }. Only at Cloudflare: { $only }.
azworkspace-move-row-holds = At Cloudflare: { $value }
azworkspace-move-row-alias = CNAME at the domain itself. Cloudflare resolves it.
azworkspace-move-rows-more = and { $count } more DNS records
azworkspace-move-copied = { $added } of { $sent } DNS records added. Cloudflare did not take { $refused }.
azworkspace-move-paste-title = DNS records that were not found
azworkspace-move-paste-label = Zone file
azworkspace-move-paste-placeholder = Paste zone file of your old provider
azworkspace-move-paste-read = Read file
azworkspace-move-paste-empty = Paste a zone file first.
azworkspace-move-file-read = The file has { $lines } DNS records. { $cannot } of them cannot be copied.
azworkspace-move-check = Check again
azworkspace-move-copy = Add DNS records
azworkspace-move-copy-count = Add { $count } DNS records
azworkspace-move-next = Next: name servers
azworkspace-move-not-ready = Add the missing DNS records first, and turn DNSSEC off at your registrar.
azworkspace-move-not-looked = The table and DNSSEC are not read yet. Press Check again.
azworkspace-move-confirm-title = Add { $count } DNS records at Cloudflare
azworkspace-move-confirm-what = The app adds { $count } DNS records to { $domain } at Cloudflare.
azworkspace-move-confirm-dns-only = Each one is “DNS only” and has the same value as at your old name servers.
azworkspace-move-confirm-left-alone = DNS records that are at Cloudflare already do not change.
azworkspace-move-confirm-no-change = The old name servers still answer for { $domain }.
azworkspace-move-confirm-go = Add { $count } DNS records
azworkspace-move-cancel = Back
azworkspace-move-servers-lead = Open the settings of { $domain } at your registrar, choose your own name servers and enter these two:
azworkspace-move-servers-only = Enter only these two. Remove all old name servers from the list.
azworkspace-move-old-title = Old name servers
azworkspace-move-old-lead = Keep these. You need them to go back.
azworkspace-move-switched = I changed the name servers
azworkspace-move-to-lines = Back to DNS records
azworkspace-move-wait-looking = Checking registry
azworkspace-move-wait-note = Takes minutes, sometimes a day or two.
azworkspace-move-wait-servers = Name servers to enter
azworkspace-move-look = Check now
azworkspace-move-back = Undo move
azworkspace-move-verify-lead = The domain is active at Cloudflare. The app checks every DNS record at the new name servers.
azworkspace-move-verifying = Checking the new name servers.
azworkspace-move-done = The DNS of { $domain } is at Cloudflare. All DNS records are there.
azworkspace-move-done-old = The DNS records at your old provider are unchanged.
azworkspace-move-done-zone = The domain stays at Cloudflare.
azworkspace-move-done-lines = Change the DNS records of { $domain } at Cloudflare from now on.
azworkspace-move-back-title = Undo move of { $domain }?
azworkspace-move-back-what = The app shows the old name servers. Enter them at your registrar.
azworkspace-move-back-zone = The domain stays at Cloudflare.
azworkspace-move-back-wait = Until the old name servers are back, some visitors may still see the new ones. This takes minutes, sometimes a day or two.
azworkspace-move-back-go = Show old name servers
azworkspace-move-gone-lead = Enter these name servers for { $domain } at your registrar:
azworkspace-move-gone-none = The app has no old name servers saved. Ask your registrar for them.
azworkspace-move-gone-note = The domain stays at Cloudflare until you delete it there.
azworkspace-move-again = Start again
azworkspace-move-card-title = Move DNS to Cloudflare
azworkspace-move-card-info = The domain stays at its registrar.
azworkspace-move-card-start = Move DNS
azworkspace-move-card-open = Open move
azworkspace-move-card-lines = A move has started. The DNS records are being copied.
azworkspace-move-card-servers = A move has started. Change the name servers at your registrar.
azworkspace-move-card-wait = A move waits for the name servers.
azworkspace-move-card-verify = A move is almost done. The DNS records are being checked.
azworkspace-move-card-done = The DNS is at Cloudflare.
azworkspace-move-card-gone = The move was stopped. Enter the old name servers at your registrar.
azworkspace-move-log-done = The DNS of { $domain } is at Cloudflare now.
azworkspace-move-busy-open = Loading move
azworkspace-move-busy-start = Adding domain to Cloudflare
azworkspace-move-busy-paste = Reading zone file
azworkspace-move-busy-copy = Adding DNS records at Cloudflare
azworkspace-move-busy-check = Comparing DNS records
azworkspace-move-busy-verify = Checking new name servers
azworkspace-move-busy-save = Saving move
azworkspace-move-busy-look = Checking registry
azworkspace-move-busy-key = Checking token

## The groups file (ws_groups_file.rs, groups_settings)
azworkspace-groups-file-title = Groups file
azworkspace-groups-file-info = The groups, their people and roles as one signed file in the drive folder.
azworkspace-groups-file-write = Save groups file
azworkspace-groups-file-read = Open groups file
azworkspace-groups-file-written = Wrote { $groups } groups and { $members } memberships, version { $rev }.
azworkspace-groups-file-imported = The groups were replaced: { $groups } groups and { $members } memberships.
azworkspace-groups-file-imported-repaired = The groups were replaced: { $groups } groups and { $members } memberships. { $repairs ->
    [one] One thing was
   *[other] { $repairs } things were
} repaired on the way.
azworkspace-groups-file-missing = There is no groups file in { $folder }.
azworkspace-groups-key-missing = The folder { $folder } has a groups file, but not the public key that checks it.
azworkspace-groups-sheet-import = Groups file
azworkspace-groups-import-title = Replace groups?
azworkspace-groups-import-lead = The file holds { $groups } groups and { $members } memberships, version { $rev }.
azworkspace-groups-import-key-own = The signature is checked with the key of this computer.
azworkspace-groups-import-key-other = The signature is checked with the key from the folder, not with a key of this computer. Anyone who can write to the folder could have put it there. Replace the groups only if this is the key of your workspace:
azworkspace-groups-import-warning = This replaces the { $groups } groups and { $members } memberships here with the ones of the file. People of the file who are not in this workspace are left out.
azworkspace-groups-import-not-newer = The file has version { $file } of the groups. Here it is version { $here }. Only a newer file can replace the groups.
azworkspace-groups-import-old = The file is not newer than the groups here.
azworkspace-groups-import-go = Replace groups
azworkspace-groups-import-nothing = No file was read.
azworkspace-busy-groups-write = Saving groups file
azworkspace-busy-groups-read = Reading groups file

## Secret stores and kept secrets (secret_stores.rs, secrets_flow.rs)
azworkspace-store-kind-libsql = Turso database
azworkspace-store-kind-vault = Vault
azworkspace-store-kind-azlin = File on this computer
azworkspace-store-access-ro = Read only
azworkspace-store-access-rw = Read and write
azworkspace-kept-scope-org = Organization
azworkspace-kept-scope-repo = Repository
azworkspace-kept-scope-env = Environment
azworkspace-kept-scope-runner = Runner
azworkspace-kept-scope-line-org = Whole organization
azworkspace-kept-scope-line-repo = Repository { $target }
azworkspace-kept-scope-line-env = Environment { $target }
azworkspace-kept-scope-line-runner = Runner { $target }
azworkspace-store-err-not-found = This store or secret is not there any more. Reload the list.
azworkspace-store-err-exists = This name is taken already. Names that differ only in capital letters count as the same.
azworkspace-store-err-no-keyring = The keychain of this computer is not available. Sign in to the computer again, then reload. On Linux, GNOME Keyring or KWallet has to run.
azworkspace-store-err-keyring-denied = Azlin was not allowed to read the key. Nothing was changed. Try again.
azworkspace-store-err-account-token = This is an account token, not a database token. A database does not accept it, and an account token with full access can delete every database of its group. It was not kept. Make a database token instead: open the database in the Turso dashboard and create a token there, or run turso db tokens create followed by the database name. Add --read-only for a token that a runner uses.
azworkspace-store-err-token-rejected = The store did not accept this token. Check that it belongs to this database and has not run out. Make a new database token if needed.
azworkspace-store-err-unreachable = The store cannot be reached. Check the address and the network, then try again.
azworkspace-store-err-read-only = The token of this store may only read. To change secrets here, connect the store with a token that can also write.
azworkspace-store-err-active = This is the active store. Make another store active first, then delete this one.
azworkspace-store-err-built-in = The local store is always there. It cannot be deleted.
azworkspace-store-err-bad-name = This name is not allowed. A store name is one word of letters, digits, dots, hyphens and underscores. A secret name has letters, digits and underscores and does not start with a digit. A name must not look like a token.
azworkspace-store-err-bad-address = This address is not allowed. A Turso address starts with libsql://, a vault address with https://, and a local file is a full path.
azworkspace-store-err-too-large = Too long. At most { $max } are allowed.
azworkspace-store-err-too-many = The list is full. At most { $max } entries are allowed.
azworkspace-store-err-damaged = What the store holds is damaged and cannot be read.
azworkspace-store-err-missing-key = The key { $item } of this store is not on this computer. The store may come from another computer. Connect the store again.
azworkspace-store-err-not-built = Secret stores are not part of this build yet.
azworkspace-store-err-failed = The store could not do this. Try again. If it keeps failing, look at the log.
azworkspace-kept-err-conflict = Somebody changed this secret meanwhile. It is at version { $version } now. Nothing was overwritten. Reload the value, then edit it again.
azworkspace-kept-check-denied = The check on this computer failed. The value stays hidden.
azworkspace-kept-check-open = The question of this computer is still open. Answer it first.
azworkspace-kept-check-cancelled = The check was closed. The value stays hidden.
azworkspace-kept-check-unavailable = This computer cannot ask for a check, so no value is shown.
azworkspace-kept-check-show = Show value of { $name }
azworkspace-kept-check-edit = Edit value of { $name }
azworkspace-kept-not-allowed = Only admins and owners of the workspace may change stores and secrets.
azworkspace-store-name-empty = Enter a name for the store.
azworkspace-store-limit-name = The name is longer than { $max } characters.
azworkspace-store-limit-address = The address is longer than { $max } characters.
azworkspace-store-address-empty = Enter the address of the store.
azworkspace-store-token-empty = Paste the token of the store.
azworkspace-store-limit-token = The token is longer than { $max } characters. A database token is shorter. Check what was pasted.
azworkspace-kept-name-empty = Enter the name of the secret.
azworkspace-kept-limit-name = The name is longer than { $max } characters.
azworkspace-kept-target-empty = Enter what the scope names.
azworkspace-kept-limit-target = This is longer than { $max } characters.
azworkspace-kept-target-rule-repo = A repository is a name or owner/name. Use letters, digits, dots, underscores and hyphens.
azworkspace-kept-target-rule-env = An environment is one word of letters, digits, dots, underscores and hyphens, for example production.
azworkspace-kept-target-rule-runner = A runner is one word of letters, digits, dots, underscores and hyphens, for example build-runner-1.
azworkspace-kept-target-rule-org = The whole organization needs no name.
azworkspace-kept-value-empty = Enter value
azworkspace-kept-limit-value = The value is larger than { $max } bytes.
azworkspace-kept-value-nul = A value cannot hold a zero byte.

## The Stores tab: the page, the sheets and the notices (ws_secrets.rs, ws_secrets_ui.rs, ws_secret_sheets.rs)
azworkspace-view-stores = Stores
azworkspace-busy-store-look = Reading stores
azworkspace-busy-store-connect = Testing token
azworkspace-busy-store-work = Updating store
azworkspace-busy-kept-ask = Waiting for your confirmation
azworkspace-busy-kept-work = Updating secret
azworkspace-stores-add = Connect store
azworkspace-stores-reload = Reload
azworkspace-stores-heading = Stores
azworkspace-stores-not-loaded = Not loaded yet
azworkspace-store-active = In use
azworkspace-store-use = Use this store
azworkspace-store-test = Test token
azworkspace-store-forget = Forget
azworkspace-store-connected-ro = { $name } is connected. Its token may only read. Press Use this store to work in it.
azworkspace-store-connected-rw = { $name } is connected. Its token may read and write. Press Use this store to work in it.
azworkspace-store-switched = { $name } is the store in use now.
azworkspace-store-tested-ro = The token of { $name } works. It may only read.
azworkspace-store-tested-rw = The token of { $name } works. It may read and write.
azworkspace-store-deleted = { $name } is forgotten on this computer. Nothing was deleted at the remote service.
azworkspace-kept-heading = Secrets in { $store }
azworkspace-kept-empty = No secrets in this store yet.
azworkspace-kept-not-loaded = The stores have not been read yet. Press Reload.
azworkspace-kept-add = New secret
azworkspace-kept-show = Show
azworkspace-kept-edit = Edit
azworkspace-kept-rotate = New value
azworkspace-kept-delete = Delete
azworkspace-kept-version = Version { $version }, { $date }
azworkspace-kept-version-only = Version { $version }
azworkspace-kept-gone = This value is no longer shown.
azworkspace-kept-saved = { $name } is saved as version { $version }.
azworkspace-kept-rotated = { $name } has a new random value. It is version { $version }.
azworkspace-kept-edited = { $name } is saved as version { $version }.
azworkspace-kept-deleted = { $name } is deleted with { $versions } versions.
azworkspace-store-sheet-connect = Connect store
azworkspace-store-name = Store name
azworkspace-store-name-ph = team-turso
azworkspace-store-name-rule = One word of letters, digits, dots, hyphens and underscores, at most { $max } characters.
azworkspace-store-address = Address
azworkspace-store-address-ph-libsql = libsql://name-organisation.turso.io
azworkspace-store-address-ph-vault = https://vault.example.org:8200
azworkspace-store-address-ph-azlin = Full path of the file, or empty for the usual file
azworkspace-store-token = Token
azworkspace-store-token-ph = Paste token
azworkspace-store-howto-libsql = Open the database in the Turso dashboard and create a token there. Or run turso db tokens create followed by the name of the database. Add --read-only for a token that a runner uses. An account token is not accepted.
azworkspace-store-howto-vault = Use a token that may read and write the secrets of the KV store, version 2, at secret/. A vault keeps its values itself.
azworkspace-store-howto-azlin = A file on this computer. Leave the address empty for the usual file.
azworkspace-store-connect-go = Connect
azworkspace-store-sheet-delete = Forget store
azworkspace-store-delete-title = Forget { $name }?
azworkspace-store-delete-lead = Removes the entry and its token from this computer. The secrets stay at the service.
azworkspace-store-delete-go = Forget store
azworkspace-kept-sheet-new = New secret
azworkspace-kept-new-intro = Kept in { $store }
azworkspace-kept-name = Name
azworkspace-kept-name-ph = PAGES_DEPLOY_KEY
azworkspace-kept-name-rule = Letters, digits and underscores, not starting with a digit, at most { $max } characters. The name works as a variable of a job. It must not look like a token.
azworkspace-kept-scope = Applies to
azworkspace-kept-target = Name
azworkspace-kept-target-ph = Name
azworkspace-kept-runner-here = This computer
azworkspace-kept-target-hint-org = The whole organization needs no name.
azworkspace-kept-target-hint-repo = The repository: a name or owner/name, at most { $max } characters.
azworkspace-kept-target-hint-env = The environment: one word, for example production, at most { $max } characters.
azworkspace-kept-target-hint-runner = The runner: one word, for example build-runner-1, at most { $max } characters.
azworkspace-kept-value = Value
azworkspace-kept-value-ph = Paste value
azworkspace-kept-value-note = At most { $max } bytes.
azworkspace-kept-save = Save
azworkspace-kept-random = Use random value
azworkspace-kept-sheet-shown = Value
azworkspace-kept-hide = Hide
azworkspace-kept-sheet-edit = Edit secret
azworkspace-kept-edit-new = New value
azworkspace-kept-edit-reload = Reload
azworkspace-kept-edit-blind = The current value is not shown on this computer. The change is saved only if nobody changed the secret since this sheet was opened.
azworkspace-kept-edit-blind-reload = The next save replaces version { $version }.
azworkspace-kept-edit-blind-same = The secret is still at version { $version }.
azworkspace-kept-sheet-rotate = New value
azworkspace-kept-rotate-title = Replace value of { $name }?
azworkspace-kept-rotate-lead = The secret gets a random value as its next version. Jobs get the new value from now on.
azworkspace-kept-rotate-go = Replace value
azworkspace-kept-sheet-delete = Delete secret
azworkspace-kept-delete-title = Delete { $name } from { $store }?
azworkspace-kept-delete-lead = Deletes the secret and all its versions. This can't be undone.
azworkspace-kept-delete-other-scope = A secret of the same name in another scope stays, so the runners keep seeing the name.
azworkspace-kept-delete-go = Delete secret

# Networks, the programs on a server, the mesh of runners.
azworkspace-networks-kind-pages = Website network
azworkspace-networks-kind-runners = Runners
azworkspace-networks-not-allowed = Only admins and owners of the workspace may change the networks.
azworkspace-networks-name-empty = Enter a name for the network.
azworkspace-networks-name-invalid = A network name has at most { $max } letters, digits, dots, dashes or underscores, and does not start with a dot or a dash.
azworkspace-networks-exists = A network called { $name } is there already.
azworkspace-networks-limit = There can be at most { $max } networks.
azworkspace-networks-unknown = Network not found
azworkspace-networks-in-use = { $count ->
    [one] The network still serves one website. Move the website first.
   *[other] The network still serves { $count } websites. Move them first.
}
azworkspace-networks-limit-members = A network takes at most { $max } servers.
azworkspace-networks-member-needs-program = { $program } is not on this server yet. Install it first.
azworkspace-pages-limit-networks = A website can use at most { $max } networks.
azworkspace-pages-network-needs-proxy = Only a website on your own servers can use a network.
azworkspace-pages-vm-from-network = The servers of this website come from its networks. Change the networks instead.
azworkspace-pages-rollout-needs-proxy = Only a website on your own servers has versions to roll out.
azworkspace-pages-rollout-needs-network = Put the website in a network with a server first.
azworkspace-pages-rollout-percent = Enter 1 to 100 percent of visitors.
azworkspace-pages-rollout-no-live = No version is live yet. Roll the first one out to 100 percent.
azworkspace-pages-rollout-same = This version is the live one already.
azworkspace-pages-preview-minutes = A preview lasts between { $least } and { $most } minutes.
azworkspace-pages-state-differs = { $count ->
    [one] One server does not agree with the others
   *[other] { $count } servers do not agree with the others
}
azworkspace-pages-state-rollout = { $version } goes to { $percent } percent of the visitors
azworkspace-pages-agree-unknown = Not compared between servers yet
azworkspace-pages-agree-all = { $count ->
    [one] The server is as it should be
   *[other] All { $count } servers agree
}
azworkspace-pages-agree-differs = { $agree } of { $total } servers agree. These do not: { $vms }
azworkspace-pages-delivery-missed = { $done } of { $total } servers took it. These did not: { $vms }
azworkspace-pages-delivery-unsure = No answer from { $unsure }. The list of servers shows whether it arrived.
azworkspace-pages-delivery-missed-and-unsure = { $done } of { $total } servers took it. These did not: { $vms }. No answer from { $unsure }. The list of servers shows whether it arrived.
azworkspace-pages-backend-unreachable = No server answered
azworkspace-pages-backend-not-built = { $what } is not connected to this window yet.
azworkspace-pages-backend-failed = The servers did not do it. The log has the reason.
azworkspace-pages-backend-no-site = The servers do not have the website { $host }.
azworkspace-pages-backend-no-version = The servers do not have version { $version }.
azworkspace-pages-backend-previews-full = A website may have at most { $max } preview links at once. End one first.
azworkspace-pages-backend-key-failed = Keychain did not answer: { $why }
azworkspace-program-step-connect = Check host key
azworkspace-program-step-copy = Copy program
azworkspace-program-step-install = Set up service
azworkspace-program-step-check = Test program
azworkspace-program-failed = The install stopped. The log has the reason.
azworkspace-program-failed-at = The install stopped at step { $step } of { $of }. The log has the reason.
azworkspace-program-unreachable = The server does not answer.
azworkspace-program-host-key-changed = The host key of the server is not the one you confirmed. Check that it is still your server.
azworkspace-program-not-built = { $what } is not connected to this window yet.
azworkspace-program-needs-role = The server needs the role for { $program } first.
azworkspace-program-needs-host-key = Confirm the host key of { $vm } first.
azworkspace-program-no-key = The server has no key to sign in with.
azworkspace-program-name-taken = Another server has a program called { $name } already.
azworkspace-mesh-unreachable = The program does not answer.
azworkspace-mesh-gone = The request is gone: it ended or was answered.
azworkspace-mesh-code-differs = This is not the code of the request. Nothing was accepted.
azworkspace-mesh-not-built = { $what } is not connected to this window yet.
azworkspace-mesh-failed = That did not work. The log has the reason.
azworkspace-mesh-no-machine = There is no machine called { $name }.
azworkspace-mesh-members-unread = Runners of the network not shown: { $why }
azworkspace-mesh-relay-no-hybrid = The relay { $relay } cannot be used: its connection does not resist quantum computers.
azworkspace-mesh-relay-silent = The relay { $relay } does not answer: { $why }
azworkspace-mesh-host-key-new = The host key of { $host } is not confirmed yet. Nothing was sent.
azworkspace-mesh-limit = Only the first { $max } entries are shown.
azworkspace-mesh-notify-title = Runner wants to join
azworkspace-mesh-notify-body = { $name } wants to join your runners.

# The screens of the networks, the programs on a server, the calls to the machines, the mesh of runners.
azworkspace-backend-sample = Sample data: nothing here reaches a real machine.
azworkspace-cli-same = In a terminal:
azworkspace-view-networks = Networks
azworkspace-busy-mesh = Updating runners
azworkspace-busy-mesh-look = Checking runners
azworkspace-busy-network = Updating network
azworkspace-busy-pages-deploy = Uploading new version
azworkspace-busy-pages-workflow = Writing workflow
azworkspace-busy-pages-folder = Reading folder
azworkspace-busy-pages-look = Checking servers
azworkspace-busy-pages-preview = Creating preview link
azworkspace-busy-pages-rollout = Updating servers
azworkspace-busy-pages-remove = Taking website offline
azworkspace-busy-program = Installing program
azworkspace-programs-title = Programs
azworkspace-program-purpose-azproxy = Serves your websites to visitors.
azworkspace-program-purpose-azci = Builds and tests, together with the other runners.
azworkspace-program-absent = Not installed
azworkspace-program-installed = Installed: { $version }
azworkspace-program-install = Install
azworkspace-program-update = Update
azworkspace-program-both = Install both
azworkspace-program-again = Try again
azworkspace-program-busy = Another install is running. Wait until it is done.
azworkspace-program-host-key-first = Confirm the host key of the server first.
azworkspace-program-running = { $program } is being installed.
azworkspace-program-show-steps = Show steps
azworkspace-program-sheet = Install program
azworkspace-program-sheet-head = { $program } on { $server }
azworkspace-program-none = No installation to show.
azworkspace-program-of-total = Program { $index } of { $total }
azworkspace-program-step-line = [{ $n }/{ $of }] { $what }
azworkspace-program-step-done = done
azworkspace-program-step-failed = stopped here
azworkspace-program-step-running = running
azworkspace-program-step-waiting = waiting
azworkspace-program-wait = This takes a minute or two.
azworkspace-program-done = { $program } is now on { $server } ({ $version }).
azworkspace-program-done-log = { $program } was put on { $server }.
azworkspace-program-port = It answers on port { $port }.
azworkspace-program-joined = It joined the network { $name }.
azworkspace-program-ready-azproxy = It is ready to serve websites.
azworkspace-program-ready-azci = It is ready to build.
azworkspace-program-pick-network = Choose the network it belongs to.
azworkspace-program-to-networks = Choose network
azworkspace-networks-hint-pages = A second network serves some websites from other servers.
azworkspace-networks-hint-runners = A second network keeps some runners apart.
azworkspace-networks-new = New network
azworkspace-networks-none = No network yet. The first one is created when you install a program on a server.
azworkspace-networks-none-open = No network is open.
azworkspace-networks-counts = Servers: { $servers }. Websites: { $pages }.
azworkspace-networks-servers = Servers
azworkspace-networks-no-servers = No server in this network yet.
azworkspace-networks-pages = Websites
azworkspace-networks-no-pages = No website uses this network yet.
azworkspace-networks-add-server = Add server
azworkspace-networks-remove-server = Remove
azworkspace-networks-sheet-network = Network
azworkspace-networks-sheet-new = New network
azworkspace-networks-sheet-add = Add server
azworkspace-networks-sheet-remove = Remove server
azworkspace-networks-name = Name
azworkspace-networks-name-ph = for example edge
azworkspace-networks-name-rule = At most { $max } letters, digits, dots, dashes or underscores.
azworkspace-networks-create = Create
azworkspace-networks-add = Add
azworkspace-networks-add-none = No other server has the role. Add a server first, or give a server the role under Servers.
azworkspace-networks-install-first = Install first
azworkspace-networks-needs-program = { $program } not installed yet
azworkspace-networks-remove-ask = Take { $server } out of { $network }?
azworkspace-networks-remove-note = Removes the server from this network. The server stays as it is.
azworkspace-networks-remove-go = Remove server
azworkspace-networks-served-by = Served by
azworkspace-networks-your-servers = Own servers
azworkspace-networks-learned-joined = This network also has { $servers }.
azworkspace-networks-learned-left = { $servers } is no longer in this network.
azworkspace-networks-learned-both = This network also has { $joined }, but no longer { $left }.
azworkspace-networks-unsent = Not sent yet
azworkspace-networks-unsent-silent = Not sent yet: no server answers
azworkspace-try-again = Try again
azworkspace-pages-add-your-servers = Your servers serve this website.
azworkspace-pages-network-added = The website uses this network now.
azworkspace-pages-network-removed = The servers of this network keep serving the website until it is taken off them. In a terminal: { $command }
azworkspace-pages-servers-title = On your servers
azworkspace-pages-chip-rollout = { $version }: { $percent } % of visitors
azworkspace-pages-chip-staged = waiting { $version }
azworkspace-pages-chip-problem = problem
azworkspace-pages-deploy = Deploy
azworkspace-pages-preview = Preview
azworkspace-pages-rollout = Roll out
azworkspace-pages-resend = Send again
azworkspace-pages-end-previews = End previews
azworkspace-pages-look = Check now
azworkspace-pages-look-none = No network has a server to look at yet.
azworkspace-pages-looked = Last checked { $ago }
azworkspace-pages-report-none = Not checked yet
azworkspace-pages-report-down = does not answer
azworkspace-pages-trouble-app = The app does not answer: { $note }
azworkspace-pages-trouble-database = The database cannot be reached: { $note }
azworkspace-pages-trouble-sign-in = The website is closed, its sign-in has no valid settings: { $note }
azworkspace-pages-trouble-functions = The server functions do not run: { $note }
azworkspace-pages-trouble-job = The job { $name } failed: { $note }
azworkspace-pages-trouble-site = { $note }
azworkspace-pages-report-live = serves { $version }
azworkspace-pages-report-staged = waiting: { $versions }
azworkspace-pages-report-rollout = { $version } at { $percent } %
azworkspace-pages-sheet-deploy = Deploy version
azworkspace-pages-sheet-into = Choose website
azworkspace-pages-into-new = New website
azworkspace-pages-sheet-rollout = Roll out version
azworkspace-pages-sheet-rollback = Roll back
azworkspace-pages-sheet-preview = Preview version
azworkspace-pages-sheet-links = Preview link
azworkspace-pages-deploy-to = Upload a new version of { $page } to: { $networks }.
azworkspace-pages-source-folder = Folder
azworkspace-pages-source-sdt = Website file (.sdt)
azworkspace-pages-deploy-folder = Website folder
azworkspace-pages-deploy-folder-ph = /path/to/site
azworkspace-pages-deploy-file = Website file (.sdt)
azworkspace-pages-deploy-file-ph = /path/to/site.sdt
azworkspace-pages-deploy-first = This is the first version. It goes live right away.
azworkspace-pages-deploy-staged = Upload without going live
azworkspace-pages-deploy-staged-note = Visitors keep seeing the live version until you roll out the new one.
azworkspace-pages-deploy-live-note = Goes live for everybody at once.
azworkspace-pages-deploy-go = Deploy
azworkspace-pages-deploy-path-empty = Enter the folder or the file first.
azworkspace-pages-deploy-framework = Framework
azworkspace-pages-deploy-framework-all = Show all
azworkspace-pages-deploy-framework-empty = Choose the framework first.
azworkspace-pages-deploy-framework-none = Azlin Pages has no template for { $name }. Choose Static HTML for finished pages.
azworkspace-pages-deploy-output = Output folder
azworkspace-pages-deploy-output-ph = dist
azworkspace-pages-deploy-output-empty = Enter the output folder first.
azworkspace-pages-deploy-not-built = This website is not built yet. Build it as its README says, then press Deploy again.
azworkspace-pages-deploy-not-built-one = This website is not built yet. Open a terminal in its folder, run { $build }, then press Deploy again.
azworkspace-pages-deploy-not-built-two = This website is not built yet. Open a terminal in its folder, run { $install } and then { $build }, then press Deploy again.
azworkspace-pages-deploy-php = { $name } needs a .sdt file: azproxy package makes it.
azworkspace-pages-workflow-write = Write workflow
azworkspace-pages-workflow-no-program = azci has no { $program } yet.
azworkspace-pages-workflow-no-command = { $name } has no build command of its own.
azworkspace-pages-workflow-no-list = The project has no { $file }.
azworkspace-pages-workflow-locks = More than one lock file: { $files }.
azworkspace-pages-workflow-no-repository = The folder is in no git repository.
azworkspace-pages-workflow-no-branch = The repository is on no branch.
azworkspace-pages-workflow-branch-not-read = The branch of the repository could not be read.
azworkspace-pages-workflow-name = { $name } cannot stand in a workflow.
azworkspace-pages-workflow-there = { $file } is there already.
azworkspace-pages-advanced = Advanced
azworkspace-pages-advanced-no-file = { $path } has no azproxy.json.
azworkspace-pages-smaller = Optimization
azworkspace-pages-smaller-pictures = Images (AVIF, WebP)
azworkspace-pages-smaller-texts = CSS, JavaScript, SVG
azworkspace-pages-smaller-copies = Compression (Brotli, gzip)
azworkspace-pages-version-is-live = { $version } (live)
azworkspace-pages-percent = { $percent } %
azworkspace-pages-minutes = { $minutes } minutes
azworkspace-pages-rollout-version = Version
azworkspace-pages-rollout-share = Share of visitors
azworkspace-pages-rollout-full = At 100 percent the version goes live for everybody.
azworkspace-pages-rollout-part = The rest of the visitors keep the live version.
azworkspace-pages-rollout-go = Roll out
azworkspace-pages-rollback-ask = Send the visitors back from { $live } to { $older }?
azworkspace-pages-rollback-note = Every server goes back. The newer version stays on the servers.
azworkspace-pages-rollback-go = Roll back
azworkspace-pages-preview-note = Opens one version for anyone with the link.
azworkspace-pages-preview-lasts = Valid for
azworkspace-pages-preview-database = The preview uses the live database. What you write or delete in it changes the website at once.
azworkspace-pages-preview-go = Create link
azworkspace-pages-links-once = The link is shown once.
azworkspace-pages-links-anyone = Anyone who has the link can open the version until it ends.
azworkspace-pages-links-gone = The link is shown only once. Create another one if you need it.
azworkspace-pages-link-on = On { $network }, { $minutes } minutes left
azworkspace-pages-done-deploy = The new version is on the servers.
azworkspace-pages-done-workflow = Written: { $file }
azworkspace-pages-done-live = { $version } is live for everybody.
azworkspace-pages-done-rollout = { $version } goes to { $percent } percent of the visitors.
azworkspace-pages-done-rollback = The visitors are back on { $version }.
azworkspace-pages-done-revoke = The preview links ended.
azworkspace-pages-done-resend = The servers got the current state again.
azworkspace-pages-done-remove = { $host } is off your servers.
azworkspace-pages-done-pause = The website is paused. Visitors read that it will be back soon. A preview link still shows it.
azworkspace-pages-done-go-on = The website is shown again.
azworkspace-pages-silent = A server has not answered for { $minutes } minutes.
azworkspace-pages-silent-title = Server does not answer
azworkspace-pages-silent-body = { $name } has not answered for { $minutes } minutes.
azworkspace-mesh-requests-title = { $count ->
    [one] 1 runner wants to join
   *[other] { $count } runners want to join
}
azworkspace-mesh-requests-note = Compare the code before you accept.
azworkspace-mesh-request-facts = { $os } { $arch }, { $minutes } minutes left
azworkspace-mesh-review = Review
azworkspace-mesh-sheet-request = Runner wants to join
azworkspace-mesh-sheet-remove = Remove runner
azworkspace-mesh-compare = Compare the code and the fingerprint with the screen of the other computer. Accept only when both are the same.
azworkspace-mesh-code = Code
azworkspace-mesh-fingerprint = Fingerprint
azworkspace-mesh-accept = Accept
azworkspace-mesh-refuse = Refuse
azworkspace-mesh-ask = Forward request
azworkspace-mesh-asked = Asked
azworkspace-mesh-asked-ago = { $minutes ->
    [0] Asked just now
   *[other] Asked { $minutes } min ago
}
azworkspace-mesh-founder-only = Only the creator of the network may accept. You can forward the request.
azworkspace-mesh-in-network = In this network
azworkspace-mesh-machines-title = Machines
azworkspace-mesh-machines-none = No runners in the network yet.
azworkspace-mesh-look = Check now
azworkspace-mesh-update = Update
azworkspace-mesh-remove = Remove
azworkspace-mesh-remove-ask = Remove { $name } from the runners?
azworkspace-mesh-remove-note = Removes the machine from the network. The machine stays as it is.
azworkspace-mesh-remove-go = Remove runner
azworkspace-mesh-sheet-host-key = Confirm host key
azworkspace-mesh-host-key-ask = Compare the fingerprint with the one on { $host }.
azworkspace-mesh-host-key-go = Confirm and update
azworkspace-mesh-state-idle = Idle
azworkspace-mesh-state-running = { $jobs ->
    [one] Runs one job
   *[other] Runs { $jobs } jobs
}
azworkspace-mesh-state-silent = { $minutes ->
    [0] Does not answer
    [one] Does not answer for 1 minute
   *[other] Does not answer for { $minutes } minutes
}
azworkspace-mesh-state-unasked = Not checked yet
azworkspace-mesh-state-unconfirmed = Host key not confirmed
azworkspace-mesh-asked-no-azci = azci does not run there
azworkspace-mesh-trust = Confirm host key
azworkspace-mesh-trust-go = It is the same
azworkspace-mesh-update-current = Up to date
azworkspace-mesh-update-other = Not the release { $version }
azworkspace-mesh-update-available = Update to { $version } available
azworkspace-mesh-update-running = Updating
azworkspace-mesh-update-failed = Last update failed
azworkspace-mesh-update-unknown = Version not known
azworkspace-mesh-done-accepted = { $name } joined the runners.
azworkspace-mesh-done-refused = { $name } was refused
azworkspace-mesh-done-asked = The creator of the network was asked about { $name }.
azworkspace-mesh-done-updated = { $name } updated
azworkspace-mesh-done-removed = { $name } was removed from the runners.
azworkspace-mesh-done-removed-not-yet = { $name } was removed from the runners. No answer, still with the old list: { $machines }.
azworkspace-mesh-done-trusted = The host key of { $name } is confirmed.
azworkspace-mesh-line-request = A runner wants to join. The Runners page has the request.
azworkspace-mesh-line-silent = A runner has not answered for { $minutes } minutes.
azworkspace-mesh-notify-setting = Notify when a runner wants to join
azworkspace-notify-title = Notifications

## The login
azworkspace-login-account = Account { $id }
azworkspace-login-create = Create new account
azworkspace-login-log-in = Log in
azworkspace-login-exists = There is an account key on this computer already. “Log in” uses it.
azworkspace-login-no-key = There is no account on this computer yet.
azworkspace-login-other-key = The key on this computer belongs to another account.
azworkspace-login-failed = The key could not be used ({ $why }).
azworkspace-login-save-failed = Could not write the account file in { $path }.
azworkspace-login-art-caption = { $month }: a painting from the Très Riches Heures
azworkspace-login-reason-as = log in as { $name }
azworkspace-login-reason-with = log in with account { $id }
azworkspace-login-used = last used { $day }
azworkspace-login-made = created { $day } on this computer
azworkspace-day-today = today
azworkspace-day-yesterday = yesterday
azworkspace-day-on = on { $day }
azworkspace-login-others = Other accounts on this computer
azworkspace-login-name-it = Name this account
azworkspace-login-rename = Change name
azworkspace-login-name-field = Name of the account
azworkspace-login-name-placeholder = Work
azworkspace-login-name-save = Save
azworkspace-login-name-taken = Another account is already called { $name }.
azworkspace-login-name-long = A name has at most { $most } characters.
azworkspace-login-details = Details
azworkspace-login-letters = Key: { $id }
azworkspace-login-asks-mac = macOS will now ask for access to your account key. Choose “Always Allow”.
azworkspace-login-asks-confirm = macOS will now ask for Touch ID or the password of this computer.
azworkspace-login-asks = Your computer will now ask for your password, to read your account key.
azworkspace-login-not-read = AzWorkspace could not read your account key.
azworkspace-login-closed = The question about your account key was closed or denied. Nothing was changed.
azworkspace-login-wrong-password = The password was not accepted, or access was denied. Nothing was changed.
azworkspace-login-locked-out = There were too many wrong answers. Your computer asks again after a while.
azworkspace-login-again = Try again
azworkspace-login-key-bad = The key of this account on this computer is damaged.
azworkspace-login-key-gone = The key of this account is no longer on this computer.
azworkspace-login-key-gone-no-code = There is no recovery code for this account here. Its files stay as they are. If another computer has this account, log in there.
azworkspace-forget = Remove this account
azworkspace-forget-title = Remove account from this computer
azworkspace-forget-what = This removes { $name } from this computer: its key and its files here.
azworkspace-forget-code-there = Your recovery code brings the account back. Keep the paper.
azworkspace-forget-code-first = Create recovery code
azworkspace-forget-failed = The key could not be removed. Nothing was changed.
azworkspace-forget-done = Account removed from this computer
azworkspace-busy-forget = Removing account
azworkspace-busy-login = Logging in
azworkspace-login-creating = Creating your account
azworkspace-login-not-kept = The key of the new account could not be saved. No account was made.
azworkspace-login-late-mac = macOS has not answered yet. Its window may be behind this one, or still open from an earlier try.
azworkspace-login-late = Your computer has not answered yet. Its question may be behind this window, or still open from an earlier try.
azworkspace-login-late-inside = Your computer has not answered about your account key. Answer its question, then press the button again.
azworkspace-forget-line = Remove { $name } from this computer
azworkspace-forget-yes = Remove account
azworkspace-forget-stays = The servers, the drives and the other accounts stay as they are.
azworkspace-forget-no-code = There is no recovery code. Without one nobody can bring this account back.
azworkspace-forget-code-unknown = Whether your recovery code still works could not be checked. Create another one first, or this account may be lost for good.
azworkspace-forget-checking = Checking that the account is yours
azworkspace-forget-code-go = Go on
azworkspace-forget-needs-login = An account is removed only after its login. You can create another account at any time.
azworkspace-forget-files = { $path } could not be removed. AzWorkspace tries again at its next start.
azworkspace-forget-key-left = The account was removed. Its key may still be on this computer. AzWorkspace removes it at the next login.
azworkspace-forget-key-unknown = Your computer did not say whether the key was removed. The files of the account are still here.
azworkspace-forget-mark-left = The key could not be removed, and the list of the accounts could not be written. The next start removes the files of this account.
azworkspace-login-signed-out = Signed out
azworkspace-login-session-expired = Your session expired. Log in again.
azworkspace-login-sign-out-failed = Could not sign out: the file in { $path } could not be deleted.
azworkspace-account-title = Account
azworkspace-account-sign-out = Sign out
azworkspace-who-unknown = This workspace does not know your account. Its code is { $code }.
azworkspace-who-copy = Copy code
azworkspace-own-ask = Is { $name } your workspace?
azworkspace-own-what = { $servers ->
    [one] 1 server
   *[other] { $servers } servers
}, { $domains ->
    [one] 1 domain
   *[other] { $domains } domains
}, { $people ->
    [one] 1 person
   *[other] { $people } people
}
azworkspace-own-yes = Yes, mine
azworkspace-own-yes-as = Yes, I am { $address }
azworkspace-own-taken = This workspace has an owner already.
azworkspace-recovery-title = Recovery code
azworkspace-recovery-needed = No recovery code yet
azworkspace-recovery-there = Written down
azworkspace-recovery-make = Create code
azworkspace-recovery-new = Replace code
azworkspace-recovery-rest = { $count ->
    [one] 1 key of this computer cannot be restored with the code yet
   *[other] { $count } keys of this computer cannot be restored with the code yet
}
azworkspace-recovery-copy-rest = Include keys
azworkspace-recovery-what = With this code and a copy of this folder you can restore the workspace and its keys on another computer. Write the code down now: it is not shown again.
azworkspace-recovery-dead = Recovery code no longer valid
azworkspace-recovery-files = These logins are files, and the code does not bring them back: { $files }
azworkspace-recovery-left = The code works from now on. These keys are not on this computer, and only the older code opens them: { $keys }. The older file is { $file }.
azworkspace-recovery-not-back = These keys did not come back: { $keys }. They are damaged, or this computer has others under the same names.
azworkspace-recovery-stores = The list of the stores for secrets cannot be read, so their keys would be missing. No code was made.
azworkspace-recovery-code = Recovery code
azworkspace-recovery-code-placeholder = XXXX-XXXX-XXXX-...
azworkspace-recovery-save = Code written down
azworkspace-recovery-typed-other = This is not the code above. Type it from your paper.
azworkspace-recovery-made = The recovery code works from now on. Save a new backup: an older one opens only with the older code.
azworkspace-recovery-enter = Use recovery code
azworkspace-recovery-go = Get everything back
azworkspace-recovery-no-code = This is no recovery code. It has 52 letters and digits.
azworkspace-recovery-other-code = This code does not open this file. It belongs to another workspace, or was replaced before or after the file was saved.
azworkspace-recovery-foreign = This file does not belong to your recovery code.
azworkspace-recovery-none-here = There is no recovery file in this folder.
azworkspace-recovery-not-read = Could not read { $path }. It was left as it is.
azworkspace-recovery-failed = The recovery code could not be used ({ $why }).
azworkspace-busy-recovery = Updating recovery code
azworkspace-team-title = Shared workspace
azworkspace-team-alone = Only you can open this workspace.
azworkspace-team-share = Share workspace
azworkspace-team-share-what = People, servers, websites and rules go into an encrypted folder that every member can read. Keys stay on this computer.
azworkspace-team-join = Join workspace
azworkspace-team-in-folder = Folder
azworkspace-team-folder = Folder that all members can write to
azworkspace-team-folder-placeholder = //server/company
azworkspace-team-read = { $place }, read { $ago }
azworkspace-team-look = Check now
azworkspace-busy-team = Reading the list
azworkspace-team-wants-in = { $address } wants to join. Their screen must show the code { $code }.
azworkspace-team-let-in = Approve
azworkspace-team-code-open = { $address } is invited until { $until }
azworkspace-team-withdraw = Cancel invitation
azworkspace-team-not-in = Cannot open the workspace yet
azworkspace-team-invite = Invite
azworkspace-team-computers = Computers
azworkspace-team-this-computer = This computer
azworkspace-team-remove-computer = Remove
azworkspace-team-add-computer = Add computer
azworkspace-team-since = Since { $since }
azworkspace-team-since-by = Since { $since }, added by { $by }
azworkspace-team-waiting = You joined. A member has to approve you. Your code is { $code }.
azworkspace-team-ended = You are not in this workspace any more.
azworkspace-team-code = Invitation code
azworkspace-team-code-placeholder = azlin-space-join:...
azworkspace-team-code-for = Send this code to { $address }. It works once and expires after seven days.
azworkspace-team-code-own = Enter this code on your other computer. It works once and expires after seven days. Keep it secret, it is as good as your key.
azworkspace-team-code-place = The workspace is in { $place }.
azworkspace-team-shared = The workspace is shared. Invite people on the page People.
azworkspace-team-joined = You joined. A member has to approve you now.
azworkspace-team-moved = New address: { $name }. Confirm the key before you use it.
azworkspace-team-yourself-first = Add yourself first: name, address, and the role Owner.
azworkspace-team-not-empty = This computer has a workspace already. Join from a computer without one.
azworkspace-team-owner-only = Only an owner of the workspace can do this.
azworkspace-team-no-folder = The folder { $path } does not exist.
azworkspace-team-no-drive = This drive is no longer in AzDrive on this computer.
azworkspace-team-place-down = The folder of the shared workspace does not answer ({ $why }).
azworkspace-team-place-taken = This folder already has a shared workspace. Ask for an invitation code to join it.
azworkspace-team-place-unfit = A workspace cannot be shared there ({ $why }).
azworkspace-team-failed = The shared workspace could not be read ({ $why }).
azworkspace-team-put-back = The shared list on the drive was repaired. Some changes may be missing.
azworkspace-team-other-state = This computer had another version of the workspace. It now has the current one. Check your last changes.
azworkspace-team-code-bad = This code does not work ({ $why }).
azworkspace-team-not-expected = { $address } is not in the list, or is in already.
azworkspace-team-not-read = Could not read { $path }. Nothing is changed until it can be read.
azworkspace-team-too-big = { $what } is too big to be shared.
azworkspace-team-line-unreadable = A change of somebody else could not be read.
azworkspace-team-line-newer = A change was made with a newer version of this app ({ $version }).
azworkspace-team-nobody = This computer is not in the shared workspace.
azworkspace-team-member-twice = This member is another person already.
azworkspace-team-other-key = Somebody confirmed another key for { $name }. Check it before you use it.
azworkspace-team-overtaken = { $name }: somebody else changed this at the same time. Their change was kept.
azworkspace-team-overtaken-rules = Somebody else changed the name or the group rules at the same time. Their change was kept.
azworkspace-team-shut-out = An administrator blocked this workspace for you. Remove that person on the page People.
azworkspace-team-owner-finishes = { $address } was removed. An owner has to open the workspace once to finish this.
azworkspace-team-other-account = This workspace belongs to another account on this computer.
azworkspace-team-account-twice = This account is another person already.
azworkspace-team-only-key = Only { $address } has the key of the shared workspace. Without this person nobody can open it any more. Share the workspace again in another folder, or remove this person later.
azworkspace-team-no-key-yet = This computer does not have the key of the shared workspace yet. It gets the key when a member who has it opens AzWorkspace.
azworkspace-team-no-own-keys = The keychain of this computer has no keys for the shared workspace.
azworkspace-team-held-up = The shared list cannot be read past a change of { $name } ({ $why }). A computer with newer data repairs it. If none does, remove { $name } on the page People.
azworkspace-team-others-first = Others are changing the shared list right now. Your changes are saved with the next check.
azworkspace-team-unsure = Your last change was sent, but the drive did not confirm it ({ $why }). AzWorkspace checks it again soon.
azworkspace-team-last-key = Only this computer has the key of the shared workspace. Open AzWorkspace on another one first.
azworkspace-team-undone = Undone: { $name }. { $why }
azworkspace-team-gone = Somebody else removed the group or the person.
azworkspace-team-unfinished = The shared list on the drive could not be repaired yet ({ $why }). AzWorkspace tries again soon.
azworkspace-team-unfinished-out = People who were removed or lost a right may still have access ({ $why }). AzWorkspace tries again soon.
azworkspace-team-unfinished-note = This computer could not save what it wrote to the shared list ({ $why }). AzWorkspace tries again soon.
azworkspace-team-damaged = Data is missing from the shared list, or was replaced ({ $why }). A computer with newer data repairs it. If none does, share the workspace again.
azworkspace-team-undecided = There are two versions of the shared list that contradict each other ({ $why }). An owner has to make a change to resolve this.
azworkspace-team-stranger = { $address } can open the workspace but is not in its list. If this does not change, remove this person.
azworkspace-team-news = { $all }
azworkspace-copy-title = Workspace backup
azworkspace-copy-what = The recovery code needs a backup of the workspace. It is one file that only the code opens. Do not keep it on this computer.
azworkspace-copy-save = Save backup
azworkspace-copy-folder = Folder
azworkspace-copy-folder-placeholder = USB drive or folder
azworkspace-copy-no-folder = Choose a folder for the backup.
azworkspace-copy-saved = Backup saved: { $path }. It opens only with your current recovery code. After you add servers or keys, or replace the code, save a new backup.{ $shared ->
        [yes] { " " }It restores a workspace of your own, not the shared one.
       *[no] { "" }
    }
azworkspace-copy-saved-without = Backup saved: { $path }. It opens only with your current recovery code. These files are not in it: { $files }. After you add servers or keys, or replace the code, save a new backup.{ $shared ->
        [yes] { " " }It restores a workspace of your own, not the shared one.
       *[no] { "" }
    }
azworkspace-copy-back = Workspace restored.{ $stays ->
        [none] { "" }
       *[other] { " " }AzCI has secrets of its own on this computer, so those of the backup were left out: { $stays }.
    }{ $aside ->
        [none] { "" }
       *[other] { " " }What was here before is kept in the same folder: { $aside }.
    }{ $keys ->
        [none] { "" }
       *[other] { " " }These keys were not restored: { $keys }.
    }
azworkspace-copy-no-workspace = There is nothing in this workspace yet.
azworkspace-copy-bring = Restore workspace
azworkspace-copy-file = Backup file
azworkspace-copy-file-placeholder = AzWorkspace.azworkspace
azworkspace-copy-not-one = { $path } is not a workspace backup, or a newer version made it.
azworkspace-copy-order-here = This computer has an order of its own in { $path }. Nothing was changed.
azworkspace-copy-not-empty = There is a workspace in { $path } already. Nothing was changed.
azworkspace-copy-failed = The backup could not be used ({ $why }).
azworkspace-busy-copy = Saving backup
azworkspace-not-allowed = Only admins and owners of the workspace may do this.

## SSH keys (ws_sshkeys.rs, ws_sshkeys_ui.rs, ws_sshagent.rs, ws_sshagent_ui.rs)

# SSH keys: the hybrid key, the steps of the hosting companies, the audit of this computer
azworkspace-ssh-key-type-unknown = The suite { $suite } is no SSH key type of this version.
azworkspace-ssh-key-test-failed = The sign-in test on { $host } did not answer as it should (code { $code }).
azworkspace-ssh-key-add-failed = The new key could not be added on { $host } (code { $code }).
azworkspace-ssh-hybrid-not-taken = { $host } did not take the post-quantum key ({ $reason }). The server keeps its Ed25519 key.
azworkspace-ssh-key-remove-failed = The old key could not be removed on { $host } (code { $code }).
azworkspace-check-auth-hybrid = Sign-in key: { $type } (post-quantum)
azworkspace-check-auth-unknown = Sign-in key: { $type }, OpenSSH version unknown
azworkspace-check-auth-can-upgrade = Sign-in key: { $type }; OpenSSH { $version } takes post-quantum keys
azworkspace-check-auth-classical = Sign-in key: { $type }; post-quantum needs OpenSSH 10.6 (server: { $version })
azworkspace-ssh-upgraded = { $server } uses a post-quantum key
azworkspace-ssh-classical-removed = Old key removed
azworkspace-ssh-classical-kept = Old key still active
azworkspace-ssh-classical-remove = Remove old key
azworkspace-ssh-classical-title = Remove old key
azworkspace-ssh-classical-ask = Remove old key from { $server }?
azworkspace-ssh-classical-remove-yes = Remove
azworkspace-busy-audit = Reading keys of this computer
azworkspace-hostkey-where = Shown in the server's web console at boot, in the lines starting with SHA256
azworkspace-paste-title = Where to paste
azworkspace-paste-other-name = Other provider
azworkspace-paste-other = Paste the key under “SSH keys” in your provider's settings
azworkspace-paste-open = Open { $company }
azworkspace-paste-checked = Checked { $day }
azworkspace-paste-hetzner-1 = In the Hetzner Console, open your project and press “Create Server”.
azworkspace-paste-hetzner-2 = Under “SSH keys”, press “Add SSH key”, paste the key and give it a name.
azworkspace-paste-hetzner-note = Hetzner adds keys to new servers only. For a running server, add the key with its password.
azworkspace-paste-digitalocean-1 = Open “Settings”, then the tab “Security”.
azworkspace-paste-digitalocean-2 = Under “SSH Keys”, press “Add SSH Key”.
azworkspace-paste-digitalocean-3 = Paste the key into “Public Key”, give it a name in “Key Name”, and press “Add SSH Key”.
azworkspace-paste-vultr-1 = Open “Orchestration”, then “SSH Keys”, and press “Add SSH Key”.
azworkspace-paste-vultr-2 = Give the key a name, paste it, and press “Add SSH Key”. Choose it when you deploy the server.
azworkspace-paste-vultr-note = Only servers deployed afterwards get the key
azworkspace-paste-linode-1 = Press your user name at the top right and choose “SSH Keys”.
azworkspace-paste-linode-2 = Press “Add an SSH Key”, give it a label, paste the key, and press “Add Key”.
azworkspace-paste-ovh-1 = In your Public Cloud project, open “Project Management”, then the tab “SSH keys”, and press “Create an SSH key”.
azworkspace-paste-ovh-2 = Give the key a name in “Name”, paste it into “Key”, and press “Add”.
azworkspace-paste-ovh-note = VPS and dedicated servers: “My services”, “SSH keys”
azworkspace-paste-worldstream-1 = In the portal, open “Compute”, “Flexible VPS”, “Settings”, and add the key there.
azworkspace-paste-worldstream-2 = Or paste it in the section “User Account” of the form “Create VPS”.
azworkspace-audit-title = Keys on this computer
azworkspace-audit-run = Check keys
azworkspace-audit-none = No SSH keys found.
azworkspace-audit-findings = To do
azworkspace-audit-truncated = Not all files listed
azworkspace-audit-agent = In agent only
azworkspace-audit-passphrase = with a passphrase
azworkspace-audit-no-passphrase = without a passphrase
azworkspace-audit-no-hosts = Used by no host
azworkspace-audit-hosts = Used for: { $hosts }
azworkspace-audit-dir-mode = The folder of the keys can be read by other users (mode { $mode }).
azworkspace-audit-file-mode = { $key } can be read by other users (mode { $mode }).
azworkspace-audit-identity-missing = The ssh config names { $file } for { $host }, but the file is not there.
azworkspace-audit-option = The ssh config sets { $option } { $value } for { $host }.
azworkspace-audit-dsa = { $key } is a DSA key. DSA is broken and OpenSSH refuses it.
azworkspace-audit-rsa-weak = { $key } is an RSA key of { $bits } bits: too short to be safe.
azworkspace-audit-rsa-short = { $key } is an RSA key of { $bits } bits: shorter than the 3072 bits that are advised.
azworkspace-audit-ecdsa = { $key } is an ECDSA key ({ $type }).
azworkspace-audit-hybrid = { $key } is a post-quantum key ({ $type }).
azworkspace-audit-pq-possible = { $key } is a { $type } key. Servers with OpenSSH 10.6 or newer take post-quantum keys.
azworkspace-audit-agent-only = { $key } is in the agent and in no file of this folder.
azworkspace-audit-unencrypted = { $key } lies on the disk without a passphrase: any program of yours can copy it.
azworkspace-audit-unused = { $key } is named by no host in the ssh config.
azworkspace-audit-old = { $key } is { $years } years old.
azworkspace-audit-duplicate = The same key is in { $files }.
azworkspace-audit-fix-keyring = Fix: keep it in the keychain of this computer.
azworkspace-audit-fix-replace = Fix: create another key and replace this one on its servers.
azworkspace-audit-fix-mode = Fix: make it readable by you only.
azworkspace-audit-fix-config = Fix: remove the line or point it at a key.
azworkspace-audit-fix-keep-one = Fix: keep one copy.
azworkspace-audit-fix-limit = Fix: set the option only for the hosts that need it.
azworkspace-audit-fix-note = Nothing to do now.

# SSH keys, part 2: the key agent, the move of a key file into the keyring, replacing a key, the password of a server
azworkspace-agent-key-not-kept = The key { $key } is not in the keychain.
azworkspace-agent-key-unreadable = The key { $key } in the keychain cannot be read.
azworkspace-agent-socket-failed = The key agent cannot open { $path }: { $reason }
azworkspace-agent-no-keys = No key in the keychain for the agent.
azworkspace-agent-not-here = The key agent runs on macOS and Linux.
azworkspace-agent-title = Key agent
azworkspace-agent-on = { $keys ->
    [one] On, one key
   *[other] On, { $keys } keys
}
azworkspace-agent-off = Off
azworkspace-agent-start = Start agent
azworkspace-agent-stop = Lock
azworkspace-agent-read-log = Show signatures
azworkspace-agent-login = Start at login
azworkspace-agent-login-failed = The login item could not be written: { $reason }
azworkspace-agent-keys = Keys
azworkspace-agent-hosts = { $count ->
    [one] One server
   *[other] { $count } servers
}
azworkspace-agent-confirm-always = Always ask
azworkspace-agent-confirm-minutes = Ask every 10 min
azworkspace-agent-confirm-never = Never ask
azworkspace-agent-automation = Allow for programs
azworkspace-agent-any = Any use, no asking
azworkspace-agent-log = Signatures
azworkspace-agent-log-line = { $ago }: { $program } for { $dest } { $name }
azworkspace-agent-program-unknown = unknown program
azworkspace-agent-ask-title = Sign request
azworkspace-agent-ask-none = No requests
azworkspace-agent-ask-who = { $program } (pid { $pid })
azworkspace-agent-ask-chain = From: { $chain }
azworkspace-agent-ask-host = Sign-in to { $host } as { $user }
azworkspace-agent-ask-forwarded = Sign-in to { $host } via another server
azworkspace-agent-ask-file = File signature ({ $namespace })
azworkspace-agent-ask-unknown = Unknown purpose: allow only if you started it
azworkspace-agent-ask-key = Key: { $key } ({ $fingerprint })
azworkspace-agent-ask-more = { $count } more waiting
azworkspace-agent-allow-once = Allow once
azworkspace-agent-allow-minutes = Allow 10 minutes
azworkspace-agent-deny = Deny
azworkspace-busy-agent = Starting agent
azworkspace-busy-move = Moving key
azworkspace-busy-move-test = Testing sign-in
azworkspace-busy-rotate = Replacing key
azworkspace-busy-first-login = Signing in
azworkspace-busy-sign-in = Changing sign-in
azworkspace-moved-title = Moved keys
azworkspace-moved-done = in the keychain
azworkspace-moved-open = move unfinished
azworkspace-moved-continue = Continue
azworkspace-moved-write-back = Write back to file
azworkspace-keymove-button = Move to keychain
azworkspace-keymove-title = Move to keychain
azworkspace-keymove-file = Key file: { $path }
azworkspace-keymove-read = Copy to keychain
azworkspace-keymove-needs-passphrase = Passphrase needed
azworkspace-keymove-passphrase = Passphrase
azworkspace-keymove-passphrase-placeholder = Passphrase
azworkspace-keymove-passphrase-wrong = The passphrase does not open this key.
azworkspace-keymove-not-moved = { $type } keys are replaced, not moved
azworkspace-keymove-read-failed = { $path } cannot be read: { $reason }
azworkspace-keymove-store-mismatch = The keychain did not give the key of { $path } back unchanged. The file stays.
azworkspace-keymove-too-many = The keychain holds as many moved keys as it can.
azworkspace-keymove-backup-title = Backup
azworkspace-keymove-backup-file = File
azworkspace-keymove-backup-paper = Paper code
azworkspace-keymove-backup-own = Have a backup
azworkspace-keymove-backup-path = Save as
azworkspace-keymove-backup-path-placeholder = /Volumes/USB/id_ed25519.azlin-backup
azworkspace-keymove-backup-pass = Backup passphrase
azworkspace-keymove-backup-again = Repeat passphrase
azworkspace-keymove-backup-pass-placeholder = At least 12 characters
azworkspace-keymove-backup-save = Save backup
azworkspace-keymove-backup-differ = Passphrases differ
azworkspace-keymove-backup-no-path = Choose location
azworkspace-keymove-backup-passphrase-short = The passphrase needs at least { $min } characters.
azworkspace-keymove-backup-failed = The backup could not be encrypted.
azworkspace-keymove-backup-write-failed = { $path } could not be written: { $reason }
azworkspace-keymove-backup-unreadable = This is no backup file of a key.
azworkspace-keymove-backup-wrong-passphrase = The passphrase does not open this backup.
azworkspace-keymove-paper-note = Write this code down
azworkspace-keymove-paper-done = Written down
azworkspace-keymove-paper-unreadable = This code cannot be read. Check every group of four.
azworkspace-keymove-own-done = Continue
azworkspace-keymove-test-title = Test sign-in
azworkspace-keymove-test = Test sign-in
azworkspace-keymove-agent-first = Start agent first
azworkspace-keymove-test-passed = { $host }: ok
azworkspace-keymove-test-failed = { $host }: no sign-in ({ $reason }).
azworkspace-keymove-no-hosts = No server uses this key
azworkspace-keymove-no-host = Skip test
azworkspace-keymove-config-title = ssh config
azworkspace-keymove-config = Add line
azworkspace-keymove-config-failed = The ssh config could not be changed: { $reason }
azworkspace-keymove-delete-ask = Delete { $path }?
azworkspace-keymove-delete = Delete file
azworkspace-keymove-delete-failed = { $path } could not be deleted: { $reason }
azworkspace-keymove-done = { $path } moved to keychain
azworkspace-keymove-write-back-failed = { $path } could not be written: { $reason }
azworkspace-keymove-written-back = Key written to { $path }
azworkspace-rotate-button = Replace key
azworkspace-rotate-title = Replace key
azworkspace-rotate-ask = Replace { $path } on { $hosts }?
azworkspace-rotate-yes = Replace
azworkspace-rotate-done = { $path } replaced ({ $type })
azworkspace-rotate-kept = { $path } unchanged: { $hosts } refused
azworkspace-rotate-no-hosts = The ssh config names no server for this key.
azworkspace-rotate-too-many = A key for more than { $max } servers is replaced in parts.
azworkspace-rotate-write-failed = { $path } could not be written: { $reason }
azworkspace-first-login-button = Add key with password
azworkspace-first-login-title = Sign in with password
azworkspace-first-login-ask = Add the key to { $server } with its password?
azworkspace-first-login-password = Server password
azworkspace-first-login-password-placeholder = Password
azworkspace-first-login-yes = Add key
azworkspace-first-login-done = Key added to { $server }
azworkspace-password-off-button = Turn off passwords
azworkspace-password-off-title = Passwords
azworkspace-password-off-ask = Turn off passwords on { $server }?
azworkspace-password-off-yes = Turn off
azworkspace-password-on-button = Turn on
azworkspace-password-off-done = { $server }: keys only
azworkspace-password-on-done = { $server }: passwords on
azworkspace-password-off-not-root = On { $host } only root can change the sign-in.
azworkspace-password-off-no-dropin = sshd on { $host } reads no sshd_config.d folder. Nothing was changed.
azworkspace-password-off-invalid = sshd on { $host } refused the change. Nothing was changed.
azworkspace-password-off-still-on = Another line of the sshd config on { $host } keeps passwords on. Nothing was changed.
azworkspace-password-off-reload-failed = sshd on { $host } could not be reloaded. Nothing was changed.
azworkspace-password-off-failed = The sign-in of { $host } could not be changed (code { $code }).
azworkspace-keymove-linux-note = Linux: other programs of your user can read the keychain
azworkspace-agent-wait = Wait
azworkspace-agent-wait-30 = 30 seconds
azworkspace-agent-wait-60 = 1 minute
azworkspace-agent-wait-300 = 5 minutes
azworkspace-agent-at-login = At login
azworkspace-agent-at-login-automation = Programs only
azworkspace-agent-at-login-window = Open on request
azworkspace-agent-at-login-off = Off
azworkspace-key-show-whole = Show whole key
azworkspace-key-show-less = Show less
azworkspace-notify-note = Notifications show only the runner's name.

## Connect of a page (connect.rs, connect_fake.rs, ws_connect.rs, ws_connect_ui.rs, ws_connect_real.rs)

azworkspace-connect-step-token = Token
azworkspace-connect-step-records = DNS records
azworkspace-connect-step-resolves = DNS answers
azworkspace-connect-step-registered = Website
azworkspace-connect-step-certificate = Certificate
azworkspace-connect-fix-new-token = Paste a new token.
azworkspace-connect-fix-token-permission = Give the token Zone Read and DNS Edit for this zone.
azworkspace-connect-fix-add-zone = Add the domain to the account, or use a token for its zone.
azworkspace-connect-fix-name-servers = Set Cloudflare's name servers at the registrar.
azworkspace-connect-fix-replace = Replace these DNS records.
azworkspace-connect-fix-wait-dns = Wait a few minutes, then try again.
azworkspace-connect-fix-dns-proof = Open port 80 on the servers, or connect with a Cloudflare token.
azworkspace-connect-fix-try-again = Try again
azworkspace-connect-fix-import-key = Paste the owner key.
azworkspace-connect-no-owner-key = No owner key on this computer.
azworkspace-connect-no-keychain = No keychain on this computer.
azworkspace-connect-owner-key-invalid = This is no owner key.
azworkspace-connect-owner-key-other = Another owner key is already saved.
azworkspace-connect-import-failed = Key not imported: { $why }
azworkspace-connect-host-invalid = { $host } is not a host name.
azworkspace-connect-addresses-count = A host points at 1 to { $most } servers.
azworkspace-connect-zone-pending = { $zone } is pending. Name servers: { $servers }
azworkspace-connect-records-in-the-way = Other DNS records at { $host }: { $records }
azworkspace-connect-orange-cloud = { $host } answers through Cloudflare's proxy: { $found }
azworkspace-connect-not-resolving = { $host } does not answer after { $minutes } minutes. Missing: { $missing }
azworkspace-connect-no-name-servers = No name servers for { $host }.
azworkspace-connect-port-80-closed = Port 80 of the servers is closed.
azworkspace-connect-register-failed = { $host } not registered: { $why }
azworkspace-connect-cert-failed = No certificate for { $host }: { $why }
azworkspace-connect-cert-names = Nothing was ordered for { $host }: { $why }
azworkspace-connect-cert-later = No certificate for { $host } yet: { $why }
azworkspace-pageconnect-button = Connect
azworkspace-pageconnect-host = Host name
azworkspace-pageconnect-host-placeholder = shop.example.com
azworkspace-pageconnect-provider = DNS at { $provider }
azworkspace-pageconnect-provider-unknown = DNS provider unknown
azworkspace-pageconnect-next = Next
azworkspace-pageconnect-way-cloudflare = Cloudflare token
azworkspace-pageconnect-way-provider = { $provider } key
azworkspace-pageconnect-way-manual = By hand
azworkspace-pageconnect-token = Cloudflare token
azworkspace-pageconnect-token-placeholder = Paste token
azworkspace-pageconnect-provider-key-field = API key
azworkspace-pageconnect-provider-key-placeholder = Paste key
azworkspace-pageconnect-save-key = Save
azworkspace-pageconnect-provider-key-empty = Paste the key first.
azworkspace-pageconnect-owner-key = Owner key
azworkspace-pageconnect-owner-key-placeholder = Paste key
azworkspace-pageconnect-import-key = Import key
azworkspace-pageconnect-owner-key-empty = Paste the key first.
azworkspace-pageconnect-network = { $name } ({ $count ->
    [one] 1 server
   *[other] { $count } servers
})
azworkspace-pageconnect-no-target = No web servers yet.
azworkspace-pageconnect-source = Source
azworkspace-pageconnect-source-placeholder = Folder, website file (.sdt) or link
azworkspace-pageconnect-source-missing = Name the folder, file or link of the website.
azworkspace-pageconnect-start = Connect
azworkspace-pageconnect-row-waiting = Waiting
azworkspace-pageconnect-row-done = Done
azworkspace-pageconnect-row-served = The servers already have the website
azworkspace-pageconnect-row-skipped = Skipped
azworkspace-pageconnect-replace = Replace
azworkspace-pageconnect-new-token = New token
azworkspace-pageconnect-again = Try again
azworkspace-pageconnect-records = DNS records to add
azworkspace-pageconnect-copy = Copy
azworkspace-pageconnect-token-missing = No token for { $zone }.
azworkspace-pageconnect-no-provider-key = No saved { $provider } key.
azworkspace-pageconnect-connected = { $host } is connected
azworkspace-busy-pageconnect-find = Finding provider
azworkspace-busy-pageconnect-step = Connecting
## The Overview's guide and its cards

azworkspace-you-title = What describes you best?
azworkspace-you-business = I have a shop or a business
azworkspace-you-team = I work with a team
azworkspace-you-builder = I build websites and software
azworkspace-you-experienced = I'm an experienced user
azworkspace-area-mail-start = Set up email
azworkspace-area-mail-add = Add mailbox
azworkspace-area-see-updates = Show updates
azworkspace-area-on = On
azworkspace-area-off = Off
azworkspace-nav-all = Show all
azworkspace-nav-fewer = Show less
azworkspace-guide-website = Publish website
azworkspace-guide-email = Email at your own domain
azworkspace-guide-files = Share files with your team
azworkspace-guide-people = Add people
azworkspace-guide-join = Join team
azworkspace-guide-ci = Run CI jobs
azworkspace-server-key-info = With this key the server lets this app in. Your hosting provider calls it SSH key.

azworkspace-guide-title = What do you want to do?
azworkspace-guide-server = Add server
azworkspace-guide-domain = Add domain
azworkspace-tile-open = Open
azworkspace-tile-people = { $count ->
    [0] No team yet
    [one] One team
   *[other] { $count } teams
}
azworkspace-tile-pages = { $count ->
    [0] No website yet
    [one] One website
   *[other] { $count } websites
}

## The nouns of hosting: runners, pages, databases

azworkspace-guide-database = Add database
azworkspace-section-databases = Databases
azworkspace-view-databases = Databases
azworkspace-databases-add = Add database
azworkspace-databases-remove = Remove database
azworkspace-databases-remove-ask = Remove { $name }? The database stays at its provider.
azworkspace-databases-name = Name
azworkspace-databases-name-ph = Blog
azworkspace-databases-address = Address
azworkspace-databases-address-ph = mysql://user@db.example.com:3306/blog
azworkspace-databases-not-allowed = Only admins and owners of the workspace may change the databases.
azworkspace-databases-name-empty = Enter a name for the database.
azworkspace-databases-name-long = A name has at most { $max } characters.
azworkspace-databases-exists = A database called { $name } is there already.
azworkspace-databases-address-empty = Enter the address of the database.
azworkspace-databases-address-invalid = Enter an address like mysql://user@db.example.com:3306/blog.
azworkspace-databases-address-secret = Enter the address without a password or a token.
azworkspace-databases-limit = There can be at most { $max } databases.

# Domain Connect for Pages
azworkspace-pageconnect-way-dc = One-click (Domain Connect)
azworkspace-pageconnect-dc-note = Your browser opens the provider page where you approve the DNS records. No token or key is stored. Port 80 must be reachable for the certificate.
azworkspace-pageconnect-dc-addresses = Domain Connect supports 1 or 2 IPv4 server addresses. Pick a different target or use another method.
azworkspace-pageconnect-dc-unavailable = Domain Connect is not available for this host.
azworkspace-pageconnect-row-dc-waiting = Waiting for approval in your browser
azworkspace-pageconnect-dc-open = Open in browser
azworkspace-pageconnect-dc-copy = Copy link

# Pages pinned memory & surge headroom
azworkspace-pages-pin-needs-proxy = Only a website on your own servers can be kept in memory.
azworkspace-networks-memory-range = Memory must be between { $min } and { $max } MiB, and surge headroom must be a whole number of MiB.
azworkspace-networks-headroom-too-large = Surge headroom ({ $headroom } MiB) must be smaller than total memory ({ $memory } MiB).
azworkspace-pages-backend-pin-budget = There is not enough memory for the websites that are kept in memory, with the reserve for busy times. Raise memory-mb, lower surge-headroom-mb, or stop keeping a website in memory.
azworkspace-pages-backend-memory-full = The memory for websites is full on the server. Raise memory-mb or remove a website.
azworkspace-pages-backend-access-unsure = Nothing was published. This website may require a sign-in, and not all servers answer. Try again when all servers can be reached.
azworkspace-pages-backend-access-missing = Nothing was published. This website requires a sign-in, but the server has no sign-in settings. First set who can see the website.
azworkspace-busy-pages-pin = Saving memory settings
azworkspace-busy-pages-memory = Saving memory settings
azworkspace-pages-done-pin = The servers keep the website in memory.
azworkspace-pages-done-unpin = The servers no longer keep the website in memory.
azworkspace-pages-done-memory = Memory settings updated on the network.
azworkspace-pages-chip-pinned = In memory
azworkspace-pages-report-pinned = kept in memory
azworkspace-pages-report-memory = index { $index }, bodies { $bodies }, cache { $cache }
azworkspace-pages-pin-in-memory = Keep in memory
azworkspace-pages-sheet-memory = Memory
azworkspace-pages-memory-mb = Memory pool (MiB)
azworkspace-pages-memory-mb-ph = 2048
azworkspace-pages-surge-headroom-mb = Surge headroom (MiB)
azworkspace-pages-surge-headroom-mb-ph = 256
azworkspace-pages-memory-summary = Network { $network }: { $memory } MiB pool, { $headroom } MiB surge headroom
azworkspace-pages-memory-edit = Memory
azworkspace-save = Save

# AzCI mesh machine actions
azworkspace-mesh-update-pull-only = { $name } updates itself. Run `azci update --apply` on it.
azworkspace-mesh-remove-founder = { $name } has the owner key and stays in the network. Run `azci leave` on it to end the network.
azworkspace-mesh-remove-owner-only = Only the machine with the owner key can remove { $name } from the network.

# Databases SQL relay
azworkspace-busy-databases = Updating database relay
azworkspace-databases-access = Access
azworkspace-databases-access-ro = Read-only
azworkspace-databases-access-rw = Read-write
azworkspace-databases-access-asking = Checking whether { $host } writes to its database.
azworkspace-databases-access-reads = { $host } only reads its database.
azworkspace-databases-access-writes = { $host } writes to its database.
azworkspace-databases-access-not-said = { $host } does not say whether it writes to its database. Choose the access.
azworkspace-databases-access-choose = Choose the access first.
azworkspace-databases-alias-invalid = Enter an alias using letters, digits, _ or - (up to 40 characters, not starting with -).
azworkspace-databases-audit = Audit
azworkspace-databases-unsure = It is not known whether { $servers } took the change. Try again.
azworkspace-databases-password-may-stay = The website no longer uses the database on { $servers }. The settings there were damaged, so the password may still be among these secrets: { $secrets }. Delete the ones that you do not need.
azworkspace-databases-unbind = Disconnect
azworkspace-databases-unbind-ask = { $host } no longer uses { $name }. Its servers forget the address and the password, and the app goes back to its own SQLite file. The database stays at its provider.
azworkspace-databases-done-unbind = { $host } no longer uses the database.
azworkspace-databases-unbind-partial = { $missed } did not answer and may still use the database for { $host }. Press “Disconnect” again, or remove that server if it is gone.
azworkspace-databases-audit-filter = Filter
azworkspace-databases-audit-filter-ph = Statement, action or reason
azworkspace-databases-audit-all = All
azworkspace-databases-audit-ran = Ran
azworkspace-databases-audit-stopped = Stopped
azworkspace-databases-audit-any-time = Any time
azworkspace-databases-audit-hour = Last hour
azworkspace-databases-audit-day = Last 24 hours
azworkspace-databases-audit-week = Last 7 days
azworkspace-databases-audit-shown = { $shown } of the newest { $all } entries
azworkspace-databases-audit-empty = No audit entries recorded yet.
azworkspace-databases-audit-entry = #{ $seq } · { $time } · { $action } · { $outcome } ({ $hash })
azworkspace-databases-audit-export-csv = Export CSV
azworkspace-databases-audit-export-json = Export JSON
azworkspace-databases-audit-exported = Exported audit log as { $format } and copied it to the clipboard.
azworkspace-databases-audit-intact = Chain intact up to { $seq }.
azworkspace-databases-audit-loading = Loading audit log…
azworkspace-databases-audit-unread = The log has not been read yet.
azworkspace-databases-audit-tampered = Audit chain broken at sequence { $seq }.
azworkspace-databases-audit-verify = Verify
azworkspace-databases-backend-failed = The database relay call failed. See the log for details.
azworkspace-databases-backend-key-failed = Owner key not readable: { $why }
azworkspace-databases-backend-not-built = This build does not include { $what } for database relay calls.
azworkspace-databases-no-server = No server has { $host } yet. Deploy the website first.
azworkspace-databases-missed = { $servers } did not take the change. Try again.
azworkspace-databases-gone-meanwhile = { $host } was told to use a database that is no longer in the list. Connect the website to another one.
azworkspace-databases-page-has-one = { $host } uses { $name }. Connect it on the row of the database it should use.
azworkspace-overview-empty = Nothing set up yet
azworkspace-server-change = Change
azworkspace-server-change-title = Change server
azworkspace-model-server-programs = azproxy or azci runs on { $name } with its present address. Remove the server from the list and add it again with the new one.
azworkspace-model-domain-people = { $count } people have an address at { $name }. Remove them first.
azworkspace-domain-remove = Remove from list
azworkspace-ask-domain-title = Remove domain?
azworkspace-ask-domain = { $name } leaves the list. The domain and its DNS records do not change.
azworkspace-ask-domain-go = Remove domain
azworkspace-close-unsaved = Not saved
azworkspace-close-save = Save and close
azworkspace-close-question = Work is still running
azworkspace-close-text = If AzWorkspace closes now, it stops in the middle.
azworkspace-work-lost = A task ended without a result.
azworkspace-left-server-check = Signing out stopped a server check.
azworkspace-left-host-key = Signing out stopped a fingerprint check.
azworkspace-left-mail-server = Signing out stopped a change to the mail server.
azworkspace-left-mailbox = A mailbox was not created because you signed out.
azworkspace-left-test-mail = Signing out stopped the test mail.
azworkspace-left-names = Signing out stopped a change to a domain.
azworkspace-left-keys = Signing out stopped a change to a key.
azworkspace-left-drive = Signing out stopped a change to the team drive.
azworkspace-left-settings = Signing out stopped a change to the settings.
azworkspace-left-order = Signing out stopped an order.
azworkspace-left-page = Signing out stopped a change to a website.
azworkspace-left-update = Signing out stopped an update.
azworkspace-left-install = Signing out stopped an installation.
azworkspace-left-servers = Signing out stopped a change to the servers.
azworkspace-left-listed = A deleted server is still in the list of azproxy.
azworkspace-close-after = Close when done
azworkspace-close-now = Close now
azworkspace-close-stay = Stay
azworkspace-install-ended = { $count } apps installed, { $failed } failed.
azworkspace-storage-saved = Saved
azworkspace-databases-backend-unreachable = Could not reach the server. Check that it is online and try again.
azworkspace-databases-bind = Connect website
azworkspace-databases-bind-alias = Alias
azworkspace-databases-bind-alias-ph = main
azworkspace-databases-bind-for = Connect website to { $name }
azworkspace-databases-bind-go = Connect website
azworkspace-databases-bind-host = Website host
azworkspace-databases-bind-host-invalid = Enter a valid website host name such as wp.azlin.io.
azworkspace-databases-bind-host-opt = Website (optional)
azworkspace-databases-bind-host-ph = wp.azlin.io
azworkspace-databases-bind-limit = A database can have at most { $max } websites.
azworkspace-databases-bind-partial = Connected on { $host }, but missed: { $missed }.
azworkspace-databases-check = Check
azworkspace-databases-check-failed = Connection check failed for { $alias }.
azworkspace-databases-check-ok = Connection check succeeded for { $alias }.
azworkspace-databases-done-bind = Database connected on { $host }.
azworkspace-databases-done-secret = Password updated on { $host }.
azworkspace-databases-bind-silent = Database connected on { $host }. { $silent } did not answer. If the website is there too, connect it again later.
azworkspace-databases-secret-silent = Password updated on { $host }. { $silent } did not answer. If the website is there too, set the password again later.
azworkspace-databases-secret-partial = Password updated on { $host }, but not on: { $missed }.
azworkspace-databases-bind-partial-silent = Connected on { $host }, but missed: { $missed }. { $silent } did not answer. If the website is there too, connect it again later.
azworkspace-databases-secret-partial-silent = Password updated on { $host }, but not on: { $missed }. { $silent } did not answer. If the website is there too, set the password again later.
azworkspace-databases-health-fail = Unreachable
azworkspace-databases-health-fail-msg = Failed: { $msg }
azworkspace-databases-health-ok = Connected
azworkspace-databases-health-ok-ms = Connected ({ $ms } ms)
azworkspace-databases-refresh = Refresh
azworkspace-databases-rotate = Change password
azworkspace-databases-rotate-go = Change password
azworkspace-databases-rotate-sites = Changes the password on { $hosts }.
azworkspace-databases-secret-name = Password name
azworkspace-databases-secret-name-empty = Enter a name for the password.
azworkspace-databases-secret-name-invalid = The name has letters, digits, _, - or . (up to 64, and does not start with -).
azworkspace-databases-secret-name-ph = WP_DB_PASS
azworkspace-databases-secret-needs-bind = The database is saved, the password is not. Connect a website, then press “Change password”.
azworkspace-databases-secret-ref = Password: { $name }
azworkspace-databases-secret-value = Password (optional)
azworkspace-databases-secret-value-empty = Enter password
azworkspace-databases-secret-value-ph = Stays on your servers
azworkspace-databases-statements = Statements
azworkspace-databases-statements-empty = No statements reported for this website yet.
azworkspace-databases-statements-loading = Loading statements…
azworkspace-databases-stmt-approve = Approve
azworkspace-databases-stmt-approved = Approved
azworkspace-databases-stmt-approved-done = Statement approved
azworkspace-databases-stmt-disable = Disable
azworkspace-databases-stmt-disabled = Disabled
azworkspace-databases-stmt-disabled-done = Statement disabled
azworkspace-databases-stmt-meta = { $alias } · { $kind } · { $hits } hits
azworkspace-databases-stmt-pending = Pending
azworkspace-databases-stmt-refused = Refused

# One site: Monitor, Versions, Health
azworkspace-view-site-visitors = Visitors
azworkspace-view-site-load = Load
azworkspace-view-site-monitor = Statistics
azworkspace-view-site-versions = Versions
azworkspace-view-site-health = Health
azworkspace-view-site-changes = Changes
azworkspace-busy-site = Checking servers
azworkspace-site-failed = That did not work: { $why }
azworkspace-site-none = No website on your own servers yet
azworkspace-site-no-numbers = No numbers yet
azworkspace-site-look = Check now
azworkspace-site-refresh = Show changes now
azworkspace-site-refreshed = { $site } shows every change now.
azworkspace-busy-refresh = Loading changes
azworkspace-site-requests = Requests, 24 hours
azworkspace-site-peak = Up to { $count } a minute at { $clock }
azworkspace-site-errors = Errors
azworkspace-site-speed = Response time
azworkspace-site-p95 = 95 of 100 in { $time }
azworkspace-site-half = Half of the answers
azworkspace-site-most = 95 of 100 answers
azworkspace-site-memory = Memory
azworkspace-site-cache = From cache
azworkspace-site-surge = Many visitors from { $from } to { $to }
azworkspace-site-chart-requests = Requests per minute
azworkspace-site-chart-app = Time in the app and the database
azworkspace-site-app = App
azworkspace-site-database = Database
azworkspace-site-share = { $percent } % of visitors
azworkspace-site-version-errors = Errors { $rate }
azworkspace-site-new = New
azworkspace-site-more = Change share
azworkspace-site-taken-back = { $server } went back to version { $old } by itself { $ago }: version { $new } failed for { $newrate } of { $visitors } visitors, version { $old } for { $oldrate }.
azworkspace-site-server = Server
azworkspace-site-reported = Reported { $ago }
azworkspace-site-ready = Ready
azworkspace-site-starting = Starting
azworkspace-site-failed-state = Failed
azworkspace-site-memory-of = { $used } of { $total }
azworkspace-site-app-memory = App memory
azworkspace-site-app-memory-now = { $memory }, { $count ->
    [one] { $count } process
   *[other] { $count } processes
}
azworkspace-site-app-memory-ended = { $memory }, ended { $count ->
    [one] once
   *[other] { $count } times
}: not enough memory
azworkspace-site-app-memory-no-process = Not running
azworkspace-site-app-memory-not-started = Not started on this server
azworkspace-site-app-memory-no-answer = The app runner does not answer
azworkspace-site-app-memory-not-known = Unknown
azworkspace-site-free = Kept free
azworkspace-site-certificate = Certificate
azworkspace-site-days = { $days } days
azworkspace-site-no-certificate = None
azworkspace-site-self-signed = Self-signed, visitors get a warning
azworkspace-site-ended = Ended
azworkspace-site-without = Without { $servers }
azworkspace-site-kept = Kept in memory
azworkspace-site-not-kept = When asked for
azworkspace-site-keep = Keep in memory
azworkspace-site-release = Release
azworkspace-numbers-today = Today (UTC)
azworkspace-numbers-days = { $days } days
azworkspace-numbers-year = 1 year
azworkspace-numbers-apart = Each server
azworkspace-numbers-export = Export CSV
azworkspace-numbers-export-pages = Export pages
azworkspace-numbers-missing-hours =
    { $count ->
    [one] In one hour a server did not count.
   *[other] In { $count } hours a server did not count.
}
azworkspace-numbers-missing-days =
    { $count ->
    [one] On one day a server did not count.
   *[other] On { $count } days a server did not count.
}
azworkspace-numbers-no-answer = No answer from { $servers }. The newest numbers are missing.
azworkspace-numbers-visitors-today = Visitors today (UTC)
azworkspace-numbers-visitors-a-day = Visitors per day (UTC)
azworkspace-numbers-sum-of-days = Total of all days: { $count }
azworkspace-numbers-pages = Pages opened
azworkspace-numbers-robots = Robot requests
azworkspace-numbers-robots-count = { $count } robots
azworkspace-numbers-sign-ins = Sign-ins
azworkspace-numbers-top-pages = Top pages
azworkspace-numbers-top-sites = Came from
azworkspace-numbers-others = Others: { $count }
azworkspace-numbers-requests = Requests
azworkspace-numbers-from-memory = From memory
azworkspace-numbers-rendered = Rendered
azworkspace-numbers-in-browser = In the browser
azworkspace-numbers-made = Where answers are made
azworkspace-numbers-speed-most = 95 of 100 answers
azworkspace-numbers-sockets = Most open sockets
azworkspace-numbers-sql = Database, 95 of 100
azworkspace-numbers-functions = Server functions, 95 of 100
azworkspace-changes-site = This website
azworkspace-changes-all = Whole network
azworkspace-changes-more = Show older
azworkspace-changes-none = No changes yet
azworkspace-changes-broken = The log of { $server } was changed by somebody else.
azworkspace-changes-no-answer = No answer from { $servers }. Its changes are missing here.
azworkspace-changes-who-control = Control key { $name }
azworkspace-changes-who-publisher = Publisher { $name }
azworkspace-changes-who-login = { $name }
azworkspace-changes-who-itself = Server
azworkspace-changes-version = Version { $name } is live
azworkspace-changes-waiting = Version { $name } uploaded, not live yet
azworkspace-changes-share = Version { $name }: { $more } of the visitors
azworkspace-changes-went-back = Version { $name } failed more often: back to the version before
azworkspace-changes-pause-on = Website paused
azworkspace-changes-pause-off = Website online again
azworkspace-changes-mode-auto = New versions go live at once
azworkspace-changes-mode-staged = New versions wait for a release
azworkspace-changes-preview = Preview links: { $name }
azworkspace-changes-access = Sign-in of the website: { $name }
azworkspace-changes-access-open = Everybody can visit the website
azworkspace-changes-access-team = Only the team can visit the website
azworkspace-changes-runs-on = The app runs on { $name }
azworkspace-changes-browsers = Browser cache: { $name }
azworkspace-changes-approval = Version { $name } approved
azworkspace-changes-no-approval = No approval needed any more
azworkspace-changes-pinned = Kept in memory
azworkspace-changes-unpinned = Released from memory
azworkspace-changes-removed = Website removed
azworkspace-changes-settings = Server settings: { $more }
azworkspace-changes-owner-key = New { $name }
azworkspace-changes-link = Control link set
azworkspace-changes-no-link = Control link removed
azworkspace-changes-network = Network { $name }: { $more }
azworkspace-changes-database = Database { $name }: { $more }
azworkspace-changes-no-database = Database disconnected
azworkspace-changes-database-settings = Database settings: { $more }
azworkspace-changes-statements = Approved statements: { $name }
azworkspace-changes-statement-on = Statement { $name } approved
azworkspace-changes-statement-off = Statement { $name } blocked
azworkspace-changes-secret = Secret { $name } written
azworkspace-changes-other = { $text }
azworkspace-site-keys-title = Deploy keys
azworkspace-site-keys-new = New key
azworkspace-site-keys-none = No keys
azworkspace-site-keys-name = Name
azworkspace-site-keys-name-ph = GitHub
azworkspace-site-keys-may = May
azworkspace-site-keys-may-preview = Previews
azworkspace-site-keys-may-ask = Live after approval
azworkspace-site-keys-may-live = Live
azworkspace-site-keys-time = Works for
azworkspace-site-keys-place = Goes into
azworkspace-site-keys-place-store = Store of secrets
azworkspace-site-keys-place-show = Show once
azworkspace-site-keys-secret = Secret
azworkspace-site-keys-secret-ph = AZPAGES_KEY
azworkspace-site-keys-repository = Repository
azworkspace-site-keys-repository-ph = All
azworkspace-site-keys-make = Create key
azworkspace-site-keys-once = “{ $name }”, shown once
azworkspace-site-keys-in-the-job = In the job
azworkspace-site-keys-stop = Stop
azworkspace-site-keys-unused = Never used
azworkspace-site-keys-version = Version { $version }
azworkspace-site-keys-waits = Waits for approval
azworkspace-site-keys-let = Go live
azworkspace-site-keys-no-name = Type name
azworkspace-site-keys-no-store = No store of secrets is in use
azworkspace-site-keys-several-networks = This website is on several networks: use azproxy deploy-key
azworkspace-site-keys-taken = “{ $name }” is in the store already. Type another name
azworkspace-site-keys-running = Wait until the change before it is done
azworkspace-access-keys-ask = Replace these keys?
azworkspace-access-keys-yes = Yes
azworkspace-access-keys-no = No
azworkspace-access-keys-decide = Decide about the deploy keys
azworkspace-site-keys-used = last used { $date }
azworkspace-site-keys-by-owner = Created by the owner
azworkspace-site-keys-by = Made by { $name }
azworkspace-site-keys-by-left = Made by { $name }, who left
azworkspace-site-keys-by-other = Made by somebody else
azworkspace-site-keys-needed = “{ $name }” was stopped. Its CI needs a new key
azworkspace-site-keys-enough = Not needed
azworkspace-site-keys-left-over = “{ $name }” could not be stored. Stop it
azworkspace-site-keys-stored-done = “{ $name }” is saved
azworkspace-site-keys-stored-without = “{ $name }” is saved. Not updated: { $servers }
azworkspace-site-keys-stopped-done = “{ $name }” is stopped
azworkspace-site-keys-stopped-without = “{ $name }” is not stopped everywhere. It may still work on: { $servers }. These servers stop it when they are online again.
azworkspace-site-keys-let-done = Version { $version } goes live
azworkspace-site-keys-let-without = Version { $version } is not live everywhere. Not yet on: { $servers }
azworkspace-ask-site-key-title = Stop key?
azworkspace-ask-site-key = Jobs with “{ $name }” upload nothing any more, and its previews close.
azworkspace-ask-site-let-title = Go live?
azworkspace-ask-site-let = Version { $version } may do what is listed beside it.
azworkspace-busy-site-key-make = Creating key
azworkspace-busy-site-key-stop = Stopping key
azworkspace-busy-site-key-let = Going live
azworkspace-changes-deploy-keys = Deploy keys: { $more }
azworkspace-changes-no-deploy-keys = No deploy keys
azworkspace-changes-key-preview = Preview of version { $name }
azworkspace-busy-times = Loading times
azworkspace-times-failed = The times of the jobs could not be read: { $why }
azworkspace-times-none = No jobs in this period
azworkspace-times-time = Job time
azworkspace-times-cpu = Processor: { $time }
azworkspace-times-runs = Runs
azworkspace-times-failed-runs = { $count } failed
azworkspace-times-runs-each = { $count } runs, { $time } each
azworkspace-times-wait = Waiting, 95 of 100
azworkspace-times-cache = From cache
azworkspace-times-by-day = Job time per day (UTC)
azworkspace-times-by-week = Job time per week
azworkspace-times-most = Longest job time
azworkspace-times-slower = Slower this week
azworkspace-times-slower-was = { $before } before, { $now } now, on { $machine }
azworkspace-times-machines = Machines

# Databases: Advanced
azworkspace-advdb-nothing = This website has no database yet.
azworkspace-advdb-unknown = No answer from the servers yet.
azworkspace-advdb-running = A change of this database is running.
azworkspace-advdb-several-networks = This website is in several networks. Set its database with azproxy in each of them.
azworkspace-advdb-elsewhere = The change of the database of { $site } has finished. See the result there.
azworkspace-advdb-number-ph = Number
azworkspace-advdb-defaults = SQL defaults
azworkspace-advdb-max-running = Concurrent queries
azworkspace-advdb-read-queue = Reads that wait
azworkspace-advdb-write-queue = Writes that wait
azworkspace-advdb-deadline = Longest wait (ms)
azworkspace-advdb-cache-ttl = Keep answers (seconds)
azworkspace-advdb-cache-size = Memory for answers (MB)
azworkspace-advdb-rows = Rows of one answer
azworkspace-advdb-rate = Queries per visitor in 10 seconds
azworkspace-advdb-pool = Connections
azworkspace-advdb-timeout = Timeout (seconds)
azworkspace-advdb-columns = Secret columns
azworkspace-advdb-columns-ph = password, api_key
azworkspace-advdb-only-ours = Only our servers write to this database
azworkspace-advdb-save = Save
azworkspace-advdb-saved = Saved on every server.
azworkspace-advdb-missed = { $servers } missed the change: { $why }
azworkspace-advdb-range = { $name } is a number from { $least } to { $most }.

# Why a server did not do something (ws_answer.rs): a text of its own, and the end of "missed the change: …"
azworkspace-answer-unreachable = Cannot be reached
azworkspace-answer-silent = Does not answer
azworkspace-answer-unreadable = Unknown answer
azworkspace-answer-old = Its azproxy is too old. Update the server.
azworkspace-answer-needs-database = The website needs a database
azworkspace-answer-no-site = The website is not there
azworkspace-answer-no-version = The version is not there
azworkspace-answer-no-server = azproxy does not run there
azworkspace-answer-preparing = The pages are still being made
azworkspace-answer-not-yet = Still shows the version before
azworkspace-answer-not-seen = Not known which version it shows
azworkspace-answer-not-held-back = New versions go live at once there
azworkspace-answer-not-for-it = Not meant for this server
azworkspace-answer-no-database = The website has no database there
azworkspace-answer-database = The database does not answer or refuses the login
azworkspace-answer-statements = Approved queries do not run
azworkspace-answer-statements-unasked = Not known whether the approved queries run
azworkspace-answer-secrets = Secrets of the website are still there
azworkspace-answer-log = The log was changed by somebody else
azworkspace-answer-busy = Another change is running there
azworkspace-answer-mail-refused = Refused. Check the mail server, the user and the sender.
azworkspace-answer-stranger = This computer does not know the server
azworkspace-answer-refused = Refused: { $why }
azworkspace-answer-failed = Failed: { $why }
azworkspace-answer-unreached = Not reached: { $why }
azworkspace-answer-not-known = Not known: { $why }
azworkspace-answer-not-asked = Not asked: { $why }

# Site: Advanced
azworkspace-busy-outside = Changing the mail server
azworkspace-busy-outside-test = Sending the test mail
azworkspace-outside-mail = Mail
azworkspace-outside-host = Mail server
azworkspace-outside-host-ph = smtp.example.org
azworkspace-outside-port = Port
azworkspace-outside-port-ph = 587
azworkspace-outside-port-range = The port is a number from 1 to { $most }.
azworkspace-outside-user = User
azworkspace-outside-user-ph = No login
azworkspace-outside-password = Password
azworkspace-outside-password-ph = Password
azworkspace-outside-password-kept = Kept
azworkspace-outside-from = Sender
azworkspace-outside-from-ph = shop@example.org
azworkspace-outside-per-hour = Recipients per hour and server
azworkspace-outside-per-hour-ph = 200
azworkspace-outside-per-hour-range = Recipients per hour are a number from 1 to { $most }.
azworkspace-outside-previews = Send mails from previews
azworkspace-outside-previews-too = previews too
azworkspace-outside-kept-back = { $count ->
    [one] One mail from previews not sent, to { $to }
   *[other] { $count } mails from previews not sent, the last to { $to }
}
azworkspace-outside-kept-back-unknown = Mails from previews: number not readable
azworkspace-outside-save = Save
azworkspace-outside-saved = Mail server saved on every server.
azworkspace-outside-off = Remove
azworkspace-outside-off-done = Mail server removed from every server.
azworkspace-outside-to = Test mail to
azworkspace-outside-to-ph = you@example.org
azworkspace-outside-test = Send test mail
azworkspace-outside-last = Last mails
azworkspace-outside-line = { $what } to { $to }
azworkspace-outside-running = A change of this mail server is running.
azworkspace-outside-elsewhere = Mail server of { $site }: done, see there.
azworkspace-outside-missing = Mail server and sender are needed.
azworkspace-outside-save-first = Save first: the test uses what is saved.
azworkspace-outside-no-address = Type a mail address for the test.
azworkspace-outside-sent = Sent
azworkspace-outside-held = Preview, not sent
azworkspace-outside-changing = Version was going live or back, not sent
azworkspace-outside-refused = Refused by the mail server
azworkspace-outside-refused-here = Not a valid mail
azworkspace-outside-away = Mail server does not answer
azworkspace-outside-none = No mail server
azworkspace-outside-unreadable = Settings not readable
azworkspace-outside-limit-hour = Limit per hour reached
azworkspace-outside-limit-recipients = Too many recipients
azworkspace-outside-limit-size = Mail too large
azworkspace-outside-unknown = Not known whether it was sent
azworkspace-outside-given-up = Broken off by the app
azworkspace-outside-not-known = Unknown answer
azworkspace-outside-line-refused = { $count } refused
azworkspace-outside-hosts = Hosts
azworkspace-outside-hosts-none = None
azworkspace-outside-hosts-not-listed = Not in azproxy.json
azworkspace-outside-hosts-not-public = Private address
azworkspace-outside-hosts-here = Leads to this server
azworkspace-outside-hosts-no-address = No address
azworkspace-outside-hosts-silent = Does not answer
azworkspace-outside-hosts-port = Port is not open
azworkspace-outside-hosts-not-https = Only HTTPS is possible
azworkspace-outside-hosts-not-understood = Request not readable
azworkspace-outside-hosts-old-version = Old version
azworkspace-outside-hosts-sign-in = No login
azworkspace-outside-hosts-not-tls = Not HTTPS
azworkspace-outside-hosts-other-name = HTTPS for another host
azworkspace-ask-outside-title = Remove mail server?
azworkspace-ask-outside = { $site } sends no mails any more.

# ---- questions before something that cannot be taken back, and what was missing (21 December) ----

azworkspace-ask-title = Go on?
azworkspace-ask-other = This can't be undone.
azworkspace-ask-go = Go on
azworkspace-ask-server-title = Remove server
azworkspace-ask-server = Takes { $name } out of the list, with its key link and its websites, networks and mail assignments. The server itself keeps running.
azworkspace-ask-server-go = Remove
azworkspace-ask-mode-title = Change hosting
azworkspace-ask-mode = Your servers then serve { $page }. Its share link is removed.
azworkspace-ask-mode-go = Change
azworkspace-ask-link-title = Remove share link
azworkspace-ask-link = The link to { $page } opens nothing any more.
azworkspace-ask-link-go = Remove
azworkspace-ask-team-title = Share again
azworkspace-ask-team = This computer leaves the shared list that it cannot open. The list in the folder is not deleted. Everything this computer has of the workspace is kept. Choose another folder and invite everybody again.
azworkspace-ask-team-go = Share again
azworkspace-server-confirm = Confirm server
azworkspace-key-other = Other key
azworkspace-hostkey-set-up-again = Was the server set up again? Remove it and add it again.
azworkspace-mesh-host-key-changed = The host key of { $host } is not the one you confirmed. Nothing was sent.
azworkspace-log-azproxy = azproxy: { $text }
azworkspace-log-why = Reason: { $why }
azworkspace-pageconnect-no-address = The address of { $name } is not known. Check the server first.

# ---- Updates > Servers (21 December) ----

azworkspace-view-fleet = Servers
azworkspace-fleet-update = Update
azworkspace-fleet-update-all = Update all
azworkspace-fleet-runner = Run apps on this server
azworkspace-fleet-runs-apps = Runs apps
azworkspace-fleet-runner-done = { $server } runs apps now.
azworkspace-fleet-runner-none = The release has no app runner for this server yet.
azworkspace-fleet-runner-user = azproxy runs as a user there. The app runner needs an install with root or sudo.
azworkspace-fleet-runner-old = Update server first
azworkspace-fleet-back = Roll back
azworkspace-fleet-back-ask = Starts the programs again that ran in { $network } before the last update.
azworkspace-fleet-auto = Update automatically
azworkspace-fleet-list = Send server list
azworkspace-fleet-import = Import azproxy folder
azworkspace-fleet-adopt = Use existing installation
azworkspace-fleet-newest = Newest release: { $version }
azworkspace-fleet-empty = No servers yet
azworkspace-fleet-not-looked = Not checked yet
azworkspace-fleet-current = Up to date
azworkspace-fleet-all-current = Up to date
azworkspace-fleet-outdated = Out of date
azworkspace-fleet-count = { $count } of { $all } out of date
azworkspace-fleet-unknown = Version not known
azworkspace-fleet-other = Not the release build
azworkspace-fleet-stopped-service = Service stopped
azworkspace-fleet-outdated-tag = { $program }, old
azworkspace-fleet-stopped-tag = { $program }, stopped
azworkspace-fleet-list-tag = Server list of { $date }
azworkspace-fleet-line = { $count ->
    [one] One server is out of date.
   *[other] { $count } servers are out of date.
}
azworkspace-fleet-others = Also in this network: { $servers }
azworkspace-fleet-app-newer = AzWorkspace { $version } is out
azworkspace-fleet-app-first = Update AzWorkspace to { $version } first
azworkspace-fleet-app-update = Update AzWorkspace
azworkspace-fleet-needs-newer = Update AzWorkspace first
azworkspace-fleet-no-release = The release list does not answer. Check again later.
azworkspace-fleet-no-key = This build of AzWorkspace has no release key and can't check updates.
azworkspace-fleet-unreachable = Does not answer
azworkspace-fleet-failed = That did not work. The reason is in Activity.
azworkspace-fleet-host-key = Confirm the server first.
azworkspace-fleet-denied = The server did not accept the key.
azworkspace-fleet-other-key = This computer already has another owner key. Nothing was imported.
azworkspace-fleet-no-home = This folder holds no azproxy servers.
azworkspace-fleet-left-missed = { $servers } did not get the new server list. Send it again under Updates.
azworkspace-fleet-left-failed = The server is still in a network of azproxy and gets its websites. The reason is in Activity.
azworkspace-busy-fleet-leave = Removing server from its networks
azworkspace-fleet-other-address = This server is known at another address already.
azworkspace-fleet-alone = Servers without network
azworkspace-fleet-name-taken = Another server has this name already. Nothing was imported.
azworkspace-fleet-nothing-there = No azproxy or azci on this server.
azworkspace-fleet-unreadable = azproxy runs here. Reading it needs root or sudo.
azworkspace-fleet-taken = Added { $servers ->
    [one] one server
   *[other] { $servers } servers
} in { $networks ->
    [one] one network
   *[other] { $networks } networks
}.
azworkspace-fleet-other-owner = Added. The server takes orders from the key of another computer: import its azproxy folder.
azworkspace-fleet-keys-title = Keys imported
azworkspace-fleet-keys = The keys are in the keychain now. The folder still has them unencrypted.
azworkspace-fleet-keys-delete = Delete key files
azworkspace-fleet-keys-keep = Keep
azworkspace-fleet-keys-deleted = The key files are deleted.
azworkspace-fleet-step-updating = Updating…
azworkspace-fleet-step-preparing = Getting the app runner…
azworkspace-fleet-step-watching = Checking the websites…
azworkspace-fleet-step-updated = Updated
azworkspace-fleet-step-current = Was up to date
azworkspace-fleet-step-taken-back = Rolled back
azworkspace-fleet-step-failed = Not changed
azworkspace-fleet-step-skipped = Not updated
azworkspace-fleet-step-broken = Does not answer after the rollback
azworkspace-fleet-step-unknown = Program unknown
azworkspace-fleet-step-no-program = No matching program in the release
azworkspace-fleet-why-service = Rolled back: { $service } did not stay up
azworkspace-fleet-why-site = Rolled back: { $site } stopped answering
azworkspace-fleet-why-other = Rolled back
azworkspace-fleet-done = Up to date: { $network }
azworkspace-fleet-stopped = The update failed on { $server }. Every server runs the version of before.
azworkspace-fleet-broken = { $server } does not answer after the rollback. Look at the server.
azworkspace-fleet-not-known = It is not known what { $server } runs now. Look at the server; the reason is in Activity.
azworkspace-fleet-no-program = The release has no program for { $server }.
azworkspace-fleet-back-done = Previous version restored: { $network }
azworkspace-fleet-back-failed = The rollback failed on { $server }.
azworkspace-fleet-list-done = { $network } has the server list of { $date }.
azworkspace-fleet-list-missed = The server list of { $date } did not reach { $servers }.
azworkspace-busy-fleet-look = Checking servers
azworkspace-busy-fleet-update = Updating servers
azworkspace-busy-fleet-runner = Installing app runner…
azworkspace-busy-fleet-back = Rolling back
azworkspace-busy-fleet-import = Importing
azworkspace-busy-fleet-adopt = Reading server
azworkspace-busy-fleet-list = Sending server list

# ---- open a .sdt file (21 December) ----

azworkspace-file-open = Open website file…
azworkspace-file-title = Website
azworkspace-file-version = Version
azworkspace-file-publisher = Publisher
azworkspace-file-size = Size
azworkspace-file-needs-runner = Needs app runner
azworkspace-file-runner-missing = Needs the app runner, which no server of this network has
azworkspace-file-needs-database = Needs a database
azworkspace-file-no-servers = No web server yet. Add one first.
azworkspace-file-push = Push
azworkspace-file-push-again = Push again
azworkspace-file-copying = Copying…
azworkspace-file-checking = Checking…
azworkspace-file-done = Live
azworkspace-file-failed = Failed
azworkspace-file-unsure = No answer
azworkspace-file-pushed = Version { $version } is live on { $host }.
azworkspace-file-missed = { $servers } did not take the website. Push again.
azworkspace-file-may-have = No answer from { $servers }: the website may be live there. Push again.
azworkspace-file-missed-and-may-have = { $servers } did not take the website. No answer from { $unsure }: the website may be live there. Push again.
azworkspace-file-heading = File
azworkspace-file-changed = New version on disk
azworkspace-file-review = Show
azworkspace-file-gone = { $file } is not there any more
azworkspace-file-find = Choose file…
azworkspace-file-other = The file changed since you opened it. Open it again.
azworkspace-file-missing = There is no file at { $path }. Choose it again.
azworkspace-file-old-form = { $path } has the old format. Package the website again.
azworkspace-file-not-signed = The signature of { $path } is not valid. Get the file again.
azworkspace-file-damaged = { $path } is damaged or no website file (.sdt).
azworkspace-busy-file-read = Reading file
azworkspace-busy-file-push = Publishing website
azworkspace-sitecert-title = Certificate
azworkspace-sitecert-look = Check certificate
azworkspace-sitecert-kept = { $by }, renewed by the server
azworkspace-sitecert-by-hand = { $by }, not renewed
azworkspace-sitecert-self-signed = Self-signed, made by hand: browsers warn
azworkspace-sitecert-untrusted = From { $by }: browsers warn
azworkspace-sitecert-stand-in = None yet: browsers warn
azworkspace-sitecert-none = No answer over HTTPS
azworkspace-connect-fix-replace-certificate = Replace it with a certificate from Let's Encrypt, which the servers renew. The certificate that is there now is deleted.
azworkspace-connect-cert-self-signed = { $server } has a self-signed certificate that was made by hand. Browsers warn.
azworkspace-connect-cert-untrusted = { $server } has a certificate from { $by }. Browsers warn.
azworkspace-connect-cert-by-hand = { $server } has a certificate from { $by } that nobody renews.
azworkspace-connect-cert-stand-in = { $server } has no certificate yet.
azworkspace-connect-cert-none = { $server } does not answer over HTTPS.
azworkspace-pageconnect-look-first = Check these servers first
azworkspace-pageconnect-open-updates = Open Updates
azworkspace-busy-pageconnect-look = Checking certificate
azworkspace-connect-cert-not-said = { $server } did not answer, or does not have { $host }.
azworkspace-connect-fix-send-token = The DNS proof needs your Cloudflare token on the servers. They keep it to renew the certificate, until you press Stop renewal under Websites. Use a token for this zone only.
azworkspace-pageconnect-send-token = Send token
azworkspace-sitecert-stop = Stop renewal
azworkspace-connect-stop-failed = Renewal of { $host } not stopped: { $why }
azworkspace-ask-renewal-title = Stop renewal?
azworkspace-ask-renewal = The servers delete what renews the certificate of { $host }, a Cloudflare token included. The certificate serves until it ends.
azworkspace-ask-renewal-go = Stop renewal

# ---- access: what is taken away when a person leaves ----
azworkspace-access-place-mail = Mailbox
azworkspace-access-place-mail-admin = Mail administration
azworkspace-access-place-site = Website sign-in
azworkspace-access-place-previews = Preview links
azworkspace-access-place-shell = Server login
azworkspace-access-place-mesh = Runners
azworkspace-access-place-drive = Drive
azworkspace-access-place-pages = Automatic publishing
azworkspace-access-pages-after = A later version went live before the server heard of it: { $names }. Look at it.
azworkspace-access-cause-removed = Person removed
azworkspace-access-cause-changed = Groups or rules changed
azworkspace-access-cause-device = Device lost: { $device }
azworkspace-access-cause-back = Access came back
azworkspace-access-hand-unassigned = { $count ->
    [one] 1 entry belongs to nobody. Say whose it is.
   *[other] { $count } entries belong to nobody. Say whose they are.
}
azworkspace-access-hand-signing = Signing keys of the websites: make new ones if the person had a copy
azworkspace-access-hand-bucket = Access key of the storage { $name }: everybody uses the same one. Create another one there.
azworkspace-access-hand-provider = Login and token at { $name }: change them there
azworkspace-access-hand-database = Change password of the database { $name }
azworkspace-access-hand-runner-secret = Replace the value of the runner secret { $name }
azworkspace-access-hand-shared-place = Remove the person's access to the folder or drive of the shared workspace
azworkspace-access-hand-server-password = This server takes passwords. Change them or allow keys only.
azworkspace-access-hand-site = { $host }: visitors sign in by { $mode }, not from a list. Block the person there.
azworkspace-access-hand-rooms = Links to meeting and chat rooms: make new rooms
azworkspace-access-hand-links = Links to files end by themselves
azworkspace-access-hand-drive-key = New key for the drive { $name }: every other device needs a new invitation
azworkspace-access-open-missed = Not taken over by { $names }. Access is still open there.
azworkspace-access-open-left = { $count ->
    [one] 1 entry is still there: { $names }
   *[other] { $count } entries are still there: { $names }
}
azworkspace-access-last-admin = This is the last admin. Name another one first.
azworkspace-access-not-yourself = You cannot remove yourself. Another admin does it.
azworkspace-access-successor-needed = Choose who takes over.
azworkspace-access-successor-wrong = This person cannot take over.
azworkspace-access-device-empty = Nothing is known to be on { $device }.
azworkspace-access-not-by-hand = This is checked at the system. Try again there.
azworkspace-access-server-gone = The server is not in the workspace any more. Access there was not taken away.
azworkspace-access-address-kept = The mailbox { $address } is kept for { $name }. Release it first.
azworkspace-access-address-leaving = Access of { $address } is still being taken away.
azworkspace-access-limit-jobs = Too many open items: { $max } at most. Finish some first.
azworkspace-access-limit-holdings = Too many entries: { $max } at most.
azworkspace-access-mail-answer = The mail server did not answer as expected ({ $detail }).
azworkspace-access-mail-admin = The mail server kept its old administrator password ({ $detail }).
azworkspace-access-shell-answer = The server did not list its keys ({ $detail }).
azworkspace-access-shell-keep = The key of this computer is not on the server. Nothing was changed.
azworkspace-access-shell-own = This is the key of this computer. It stays.
azworkspace-access-log-failed = Access log not writable: { $path }
azworkspace-access-log-big = Access log too large: { $path }

# ---- access: the screens ----
azworkspace-busy-access = Checking access
azworkspace-access-check = Check access
azworkspace-access-sheet = Access
azworkspace-access-sheet-change = This removes access
azworkspace-access-sheet-owner = Who owns this?
azworkspace-access-sheet-lost = Lost device
azworkspace-access-sheet-places = Only for this group
azworkspace-access-plan-goes = Ends now
azworkspace-access-plan-foreign = Made for others, maybe by this person
azworkspace-access-plan-hand = To do by hand
azworkspace-access-plan-later = It is tried again until it is done.
azworkspace-access-foreign-goes = Remove
azworkspace-access-foreign-stays = Keep
azworkspace-access-item-admin = Administrator password and tokens. Apps signed in without a password sign in again.
azworkspace-access-item-previews = All preview links
azworkspace-access-item-app-password = App password
azworkspace-access-item-api-key = API key
azworkspace-access-item-mail-app = App with mail sign-in
azworkspace-access-successor = Who takes over?
azworkspace-access-cannot = Files already copied, and programs left on a server, stay with the person.
azworkspace-access-looking = { $count ->
    [one] 1 service is being checked
   *[other] { $count } services are being checked
 }
azworkspace-access-wait = Places are still being checked.
azworkspace-access-hours = { $count ->
    [one] Sign-in lasts 1 hour at most
   *[other] Sign-in lasts { $count } hours at most
}
azworkspace-access-links-until = Links to files end by themselves by { $day }
azworkspace-access-go-on = Remove access
azworkspace-access-open-title = Access still open
azworkspace-access-line = { $count ->
    [one] 1 item still open
   *[other] { $count } items still open
}
azworkspace-access-all-done = Nothing open any more
azworkspace-access-day-title = Is today { $day }?
azworkspace-access-day-text = { $count ->
    [one] The memberships were last compared on { $before }. If the date is right, 1 person loses access. If not, set the clock of this computer.
   *[other] The memberships were last compared on { $before }. If the date is right, { $count } people lose access. If not, set the clock of this computer.
}
azworkspace-access-day-yes = Date is correct
azworkspace-access-day-line = { $count ->
    [one] Is this date right? 1 person would lose access
   *[other] Is this date right? { $count } people would lose access
}
azworkspace-access-show = Show
azworkspace-access-again = Try again
azworkspace-access-confirm = Done
azworkspace-access-state-done = Ended
azworkspace-access-state-said = Marked as done
azworkspace-access-state-running = Running
azworkspace-access-state-waiting = Waiting
azworkspace-access-state-hand = By hand
azworkspace-access-state-ends = Ends by itself
azworkspace-access-state-open = Still open
azworkspace-access-kept-title = Kept mailboxes
azworkspace-access-kept-for = For { $name }
azworkspace-access-new-password = New password
azworkspace-access-release = Release
azworkspace-access-mailbox-open = The mailbox is not locked yet.
azworkspace-access-nobody-title = No owner
azworkspace-access-assign = Assign
azworkspace-access-owner = Person
azworkspace-access-device = Device
azworkspace-access-device-laptop = Laptop
azworkspace-access-device-desktop = Desktop
azworkspace-access-device-phone = Phone
azworkspace-access-device-tablet = Tablet
azworkspace-access-save = Save
azworkspace-access-holds = Holds
azworkspace-access-change = Change
azworkspace-access-lost = { $device } lost
azworkspace-access-lost-go = End its access
azworkspace-access-lost-rest = The other devices keep their access.
azworkspace-access-places = Access
azworkspace-access-places-all = Everyone
azworkspace-access-places-group = This group
azworkspace-access-places-none = No website, server or drive yet.
azworkspace-access-server-unknown = This server has no confirmed key.
azworkspace-access-site-answer = The website did not answer as expected ({ $detail }).
azworkspace-access-drive-answer = The drive did not answer as expected ({ $detail }).
azworkspace-access-drive-own = This is the device you are using. It stays.
azworkspace-access-drive-unknown = This computer does not have the drive.
azworkspace-access-hand-devices = Has { $count } devices, { $max } allowed: end access of the rest
azworkspace-access-hand-company-login = { $host }: set up the company login there
azworkspace-access-sheet-log = Access log
azworkspace-access-log-started = Started
azworkspace-access-log-ran-out = Ended by itself
azworkspace-access-log-assigned = Assigned
azworkspace-access-log-owner = Became the owner
azworkspace-access-log-handed-over = New password for the successor
azworkspace-access-log-released = Mailbox released
azworkspace-access-log-spared = Kept on purpose
azworkspace-access-log-by = By { $name }
azworkspace-access-log-whole = { $count ->
    [one] 1 entry, unchanged
   *[other] { $count } entries, unchanged
}
azworkspace-access-log-broken = Line { $line } was changed or is missing
azworkspace-access-rule-nowhere = Not active yet
azworkspace-access-hand-forwarding = Check forwarding, mailing lists and hooks that this person may have set up
azworkspace-access-item-mail-grant = Signed-in app or device
azworkspace-access-foreign-effect = The people concerned sign in again on what is removed.
azworkspace-access-foreign-all-go = Remove all
azworkspace-access-foreign-all-stay = Keep all
azworkspace-access-hand-ways = Check the other ways to sign in on this server
azworkspace-access-open-sessions = { $count ->
    [one] 1 open connection cannot be told apart. It is checked again until it has ended.
   *[other] { $count } open connections cannot be told apart. They are checked again until they have ended.
}
azworkspace-access-hand-foreign = { $count ->
    [one] 1 key on another mailbox may come from this person:
   *[other] { $count } keys on other mailboxes may come from this person:
}
azworkspace-access-hand-partial = Only one login of this server could be read. Check the others.
azworkspace-access-hand-device-mail = Mail of { $address }: set a new password under Mail. It ends every sign-in, also on this device.
azworkspace-access-foreign-decide = Choose what is removed and what stays.
azworkspace-access-not-asked = Not asked yet
azworkspace-access-release-ask = The next person with this address gets this mail.
azworkspace-access-lost-any = Device lost
azworkspace-access-hand-back = { $count ->
    [one] 1 entry that was removed is there again:
   *[other] { $count } entries that were removed are there again:
}
azworkspace-access-allow = Allow again
azworkspace-access-regained = The person is in the group again.
azworkspace-access-strangers-title = Not in this group
azworkspace-access-strangers-group = only for { $group }

## Runs of AzCI (runs.rs, ws_runs.rs)

azworkspace-runs-state-waiting = Waiting
azworkspace-runs-state-running = Running
azworkspace-runs-state-passed = Passed
azworkspace-runs-state-unchanged = Unchanged
azworkspace-runs-state-failed = Failed
azworkspace-runs-state-cancelled = Stopped
azworkspace-runs-state-skipped = Skipped
azworkspace-runs-state-left-out = Left out
azworkspace-runs-state-partly = Incomplete
azworkspace-runs-state-timed-out = Timed out
azworkspace-runs-state-blocked = Cannot run here
azworkspace-runs-state-lost = No answer
# $state: the state of the run; $time: how long it took, as a clock; $code: the code of the run
azworkspace-runs-line = { $state } · { $time } · { $code }
azworkspace-runs-stop = Stop
azworkspace-runs-stopped = Run { $code } was stopped.
azworkspace-runs-back = All runs
azworkspace-runs-looking = Loading runs…
azworkspace-runs-empty = No runs yet
azworkspace-runs-log-empty = No output
azworkspace-runs-failed = Runs not readable: { $why }
azworkspace-runs-stop-failed = Run not stopped: { $why }

## CI jobs (ws_ci.rs)

azworkspace-ci-open-repository-button = Open repository
azworkspace-ci-open-file-button = Open file
azworkspace-ci-again-button = Reload
azworkspace-ci-close-button = Close
azworkspace-ci-back-button = All workflows
azworkspace-ci-last-heading = Last opened
azworkspace-ci-list-not-kept = The list of last opened files was not saved: { $why }
azworkspace-ci-reading-label = Reading workflows…
azworkspace-ci-gone-label = Not there any more
azworkspace-ci-no-access-label = No read permission
azworkspace-ci-none-label = No workflows in this folder
azworkspace-ci-other-file-label = No workflow file
azworkspace-ci-open-failed = Cannot be opened: { $why }
azworkspace-ci-broken-label = Cannot be read: { $why }
azworkspace-ci-job-count = { $count ->
    [one] 1 job
   *[other] { $count } jobs
}
azworkspace-ci-step-count = { $count ->
    [one] 1 step
   *[other] { $count } steps
}
# What starts a workflow: a row lists them, separated by commas
azworkspace-ci-start-push-label = Push
azworkspace-ci-start-pull-request-label = Pull request
azworkspace-ci-start-schedule-label = Schedule
azworkspace-ci-start-by-hand-label = Manual start
azworkspace-ci-start-called-label = Another workflow
azworkspace-ci-checking-label = Checking jobs…
azworkspace-ci-check-failed = The jobs could not be checked: { $why }
azworkspace-ci-run-button = Run
azworkspace-ci-install-button = Install azci
azworkspace-ci-starting-label = Starting…
azworkspace-ci-no-repository-label = No repository for this file
azworkspace-ci-not-started = Not started: { $why }
# $jobs: the names of the jobs that this one waits for
azworkspace-ci-after-label = After { $jobs }
# Where a job runs. $why: one of the azworkspace-ci-why texts
azworkspace-ci-here-label = Runs here
# $steps: the names of the steps that publish something
azworkspace-ci-part-label = Runs here, left out: { $steps }
azworkspace-ci-own-machine-label = On its own machine: { $why }
azworkspace-ci-nowhere-label = Cannot run: { $why }
azworkspace-ci-left-condition-label = Left out: condition not met
azworkspace-ci-left-needs-label = Left out: needs { $job }
azworkspace-ci-no-engine-label = Not on this computer
azworkspace-ci-not-known-label = Not known: { $why }
# $count: how many jobs, steps or files there are beside the ones in the list
azworkspace-ci-more-label = { $count } more
azworkspace-ci-system-unknown = a system that is known only during the run
azworkspace-ci-why-needs = needs { $name }
azworkspace-ci-why-no-tool = no tool for { $name }
azworkspace-ci-why-made-up = a program is named only during the run
azworkspace-ci-why-line-break = { $name } gets an argument of several lines
azworkspace-ci-why-container = needs a container
azworkspace-ci-why-services = needs service containers
azworkspace-ci-why-not-read = { $name } was not read
azworkspace-ci-why-packages = needs the packages { $names }
azworkspace-ci-why-secret = needs the secret { $name }
azworkspace-ci-why-context = needs { $name } from GitHub
azworkspace-ci-why-network = { $name } needs the network
azworkspace-ci-why-closed = { $name } reaches { $hosts }
azworkspace-ci-why-artifact = needs the artifact { $name }
azworkspace-ci-why-output = needs { $name } from another job

# "Advanced" of a domain: Cloudflare token and DNS records
azworkspace-zone-open = Advanced
azworkspace-zone-close = Close Advanced
azworkspace-zone-token = Cloudflare token
azworkspace-zone-token-placeholder = Paste token
azworkspace-zone-token-info = Make the token at Cloudflare with { $read } and { $edit } for this domain. It is kept in the keychain of this computer.
azworkspace-zone-token-empty = Paste a token first.
azworkspace-zone-check = Check token
azworkspace-zone-need-check = Check the token first.
azworkspace-zone-save = Save
azworkspace-zone-saved = Saved
azworkspace-zone-replace = Replace
azworkspace-zone-remove = Remove
azworkspace-zone-tokens-page = Tokens at Cloudflare
azworkspace-zone-token-removed = The token is removed from this computer.
azworkspace-zone-keychain = The keychain of this computer did not work: { $why }
azworkspace-zone-keychain-denied = The question of the keychain was closed or denied.
azworkspace-zone-keychain-missing = This computer has no keychain that AzWorkspace can use.
azworkspace-zone-keychain-not-asked = The keychain has to ask you first. Try again.
azworkspace-ask-zone-token-title = Remove Cloudflare token?
azworkspace-ask-zone-token = It is removed from this computer. At Cloudflare it stays valid until you delete it there.
azworkspace-zone-row-token = Token
azworkspace-zone-row-zone = Domain
azworkspace-zone-row-read = Read DNS records
azworkspace-zone-row-change = Change DNS records
azworkspace-zone-valid = Valid
azworkspace-zone-valid-until = Valid until { $date }
azworkspace-zone-token-unknown = Cloudflare does not know this token.
azworkspace-zone-token-disabled = Disabled at Cloudflare
azworkspace-zone-token-expired = Expired
azworkspace-zone-token-inactive = Not active at Cloudflare
azworkspace-zone-found = { $zone } found
azworkspace-zone-found-waits = { $zone } found, not active yet. Name servers to set at the registrar: { $servers }
azworkspace-zone-not-listed = { $domain } not found. Missing permission: { $right }, or the domain is in another account.
azworkspace-zone-yes = Yes
azworkspace-zone-missing = No. Missing permission: { $right }
azworkspace-zone-not-known = Not known until the first change
azworkspace-zone-more-domains = This token can do more than needed. Other domains it opens: { $count }
azworkspace-zone-more-rights = This token can do more than needed. Other permissions: { $rights }
azworkspace-zone-more-both = This token can do more than needed. Other domains it opens: { $count }. Other permissions: { $rights }
azworkspace-zone-records = DNS records
azworkspace-zone-none = No DNS records yet
azworkspace-zone-look = Refresh
azworkspace-zone-search = Search
azworkspace-zone-search-placeholder = Name or value
azworkspace-zone-no-match = No DNS record found
azworkspace-zone-more-rows = { $shown } of { $count } DNS records. Search for the others.
azworkspace-zone-proxied = Cloudflare proxy on
azworkspace-zone-managed = Managed by Cloudflare
azworkspace-zone-may-not = The token may not change DNS records.
azworkspace-zone-add = Add DNS record
azworkspace-zone-add-anyway = Add anyway
azworkspace-zone-save-anyway = Save anyway
azworkspace-zone-edit = Edit
azworkspace-zone-delete = Delete
azworkspace-zone-title-add = Add DNS record
azworkspace-zone-title-edit = Edit DNS record
azworkspace-zone-title-delete = Delete DNS record
azworkspace-zone-name = Name
azworkspace-zone-name-ph = wp, or @ for the domain itself
azworkspace-zone-value-address = Address
azworkspace-zone-value-a-ph = 203.0.113.10
azworkspace-zone-value-aaaa-ph = 2001:db8::10
azworkspace-zone-value-target = Points to
azworkspace-zone-value-cname-ph = www.example.org
azworkspace-zone-value-text = Text
azworkspace-zone-value-txt-ph = v=spf1 -all
azworkspace-zone-value-mail = Mail server
azworkspace-zone-value-mx-ph = mail.example.org
azworkspace-zone-priority = Priority
azworkspace-zone-priority-ph = 10
azworkspace-zone-servers = Own servers
azworkspace-zone-now = Now: { $record }
azworkspace-zone-no-undo = This cannot be undone.
azworkspace-zone-beside = This name has a DNS record already: { $records }. With both, visitors reach either of the two addresses.
azworkspace-zone-beside-left = Nothing was changed. This name has a DNS record already: { $records }
azworkspace-zone-blocked = Not possible together with: { $records }. A name with a CNAME record can have no A, AAAA or other CNAME record.
azworkspace-zone-did-add = DNS record added: { $record }
azworkspace-zone-did-there = This DNS record was there already: { $record }
azworkspace-zone-did-change = DNS record changed: { $record }
azworkspace-zone-did-same = Nothing is different from the DNS record as it is now.
azworkspace-zone-did-delete = DNS record deleted: { $record }
azworkspace-zone-gone = This DNS record does not exist any more. Nothing was changed.
azworkspace-zone-elsewhere = Somebody changed this DNS record at Cloudflare in the meantime: { $record }. Nothing was changed here.
azworkspace-zone-of-cloudflare = Cloudflare manages this DNS record. Nothing was changed.
azworkspace-zone-unsure = No clear answer from Cloudflare. Look in the list whether this DNS record is there: { $record }
azworkspace-zone-unsure-change = No clear answer from Cloudflare. Look in the list whether the change is there.
azworkspace-zone-unsure-delete = No clear answer from Cloudflare. Look in the list whether this DNS record is still there: { $record }
azworkspace-zone-fault-name-empty = Name is missing. @ stands for the domain itself.
azworkspace-zone-fault-name = This is not a name for DNS. Letters, digits, hyphens, underscores and dots are allowed, and * at the start.
azworkspace-zone-fault-outside = This name is not in this domain.
azworkspace-zone-fault-value-empty = Enter a value for this record.
azworkspace-zone-fault-ipv4 = This is not an IPv4 address. It looks like 203.0.113.10.
azworkspace-zone-fault-ipv6 = This is not an IPv6 address. It looks like 2001:db8::10.
azworkspace-zone-fault-host = This is not a host name. It looks like www.example.org.
azworkspace-zone-fault-itself = A CNAME record cannot point to itself.
azworkspace-zone-fault-long = This text is too long. At most 2048 bytes are allowed.
azworkspace-zone-fault-text = This text has a line break or a character that cannot be used here.
azworkspace-zone-fault-priority = Priority is a number from 0 to 65535.
azworkspace-busy-zone-key = Opening the keychain…
azworkspace-busy-zone-check = Checking token…
azworkspace-busy-zone-list = Reading DNS records…
azworkspace-busy-zone-write = Sending DNS record to Cloudflare…
azworkspace-busy-zone-delete = Deleting DNS record at Cloudflare…
azworkspace-cf-key-placeholder-saved = Paste token, or leave empty for the saved one
azworkspace-cf-no-token = No token is saved for this domain. Paste one.

# ---- a new site (23 December) ----

azworkspace-newsite-new = New WordPress website
azworkspace-newsite-title = New WordPress website
azworkspace-newsite-site-title = Title
azworkspace-newsite-site-title-ph = My shop
azworkspace-newsite-admin = Admin
azworkspace-newsite-admin-ph = ada
azworkspace-newsite-email = Admin e-mail
azworkspace-newsite-email-ph = ada@example.org
azworkspace-newsite-language = Language
azworkspace-newsite-data = Database
azworkspace-newsite-data-new = Other MySQL database
azworkspace-newsite-data-address-ph = mysql://user@db.example.org:3306/shop
azworkspace-newsite-data-password = Database password
azworkspace-newsite-data-password-ph = Password of the database user
azworkspace-newsite-make = Create website
azworkspace-newsite-step-files = Get WordPress
azworkspace-newsite-step-folder = Package WordPress
azworkspace-newsite-step-servers = Copy to servers
azworkspace-newsite-step-database = Connect database
azworkspace-newsite-step-setup = Set up website
azworkspace-newsite-made-title = New website
azworkspace-newsite-done = { $host } is set up.
azworkspace-newsite-later = { $host } is still being set up. It stays closed until then.
azworkspace-newsite-was-there = This database already holds a website. Nothing in it was changed.
azworkspace-newsite-password = Password
azworkspace-newsite-password-once = Shown once. Save it in your password manager now.
azworkspace-newsite-open-admin = Open admin area
azworkspace-newsite-password-new = New admin password…
azworkspace-newsite-password-title = New admin password
azworkspace-newsite-password-ask = { $admin } gets a new password and is signed out everywhere.
azworkspace-newsite-password-go = Create password
azworkspace-newsite-password-done = The admin of { $host } has a new password.
azworkspace-newsite-log-done = { $host } was created
azworkspace-newsite-log-was-there = { $host } was created with the website in its database
azworkspace-newsite-log-open = { $host } was created, its setup is not confirmed
azworkspace-newsite-log-password-done = New admin password for { $host }
azworkspace-newsite-log-password-unchanged = The admin password of { $host } was not changed
azworkspace-newsite-log-password-open = New admin password for { $host }, not confirmed
azworkspace-newsite-admin-invalid = The admin name can have letters, digits and . _ - @, up to { $max } characters.
azworkspace-newsite-email-invalid = Enter the e-mail address of the admin.
azworkspace-newsite-database-used = { $name } is the database of { $host }. Choose another one.
azworkspace-newsite-database-mysql = WordPress needs a MySQL or MariaDB database.
azworkspace-newsite-database-silent = The servers cannot use the database: { $why }
azworkspace-newsite-setup-failed = The setup failed: { $why }
azworkspace-newsite-taken = There is already a website at { $host }.
azworkspace-newsite-folder-other = This folder belongs to { $host }. Use a copy of it for another address.
azworkspace-newsite-setup-broken = The setup.json of the folder cannot be read. Correct it, or delete it.
azworkspace-newsite-setup-password = The setup.json of the folder holds a password. Delete it: AzWorkspace makes a new one.
azworkspace-newsite-setup-value = “{ $name }” in the setup.json of the folder is not allowed. Correct it, or delete it.
azworkspace-busy-newsite = Creating website
azworkspace-busy-newpassword = Setting password
azworkspace-newsite-waits-database = { $host } waits for its database. It stays closed until it is set up.
azworkspace-newsite-waits-server = { $host } waits for a server. It stays closed until it is set up.
azworkspace-newsite-no-answer = The servers gave no answer. { $host } stays closed until it is set up.
azworkspace-newsite-not-known = A server gave an answer that this version of AzWorkspace does not know. Update AzWorkspace.
azworkspace-newsite-waits-domain = { $host } has no DNS record yet. The website opens when it points to your servers.
azworkspace-newsite-waits-answer = The database of { $host } does not answer. The website stays closed until it does.
azworkspace-newsite-wait = A website is still being worked on. Change the account when it is done.
azworkspace-newsite-no-certificate = { $host } has no HTTPS certificate yet. Choose Connect.
azworkspace-newsite-domain-elsewhere = { $host } points to { $found }. That is none of your servers.
azworkspace-newsite-password-later = The admin of { $host } gets this password within a day.
azworkspace-newsite-password-no-answer = The servers gave no answer. Try this password, then the old one.
azworkspace-newsite-password-unchanged = The password of the admin of { $host } was not changed.
azworkspace-newsite-setup-foreign = The database holds something that is no finished website. Nothing was changed.
azworkspace-newsite-setup-too-old = No server carried the order out within a day. Try again.
azworkspace-newsite-setup-no-step = This website takes no setup and no new password.

azworkspace-connect-token-unknown = Cloudflare does not know this token.
azworkspace-connect-token-disabled = This token is disabled at Cloudflare.
azworkspace-connect-token-expired = This token has expired.
azworkspace-connect-token-inactive = This token is not active at Cloudflare.
azworkspace-connect-token-lacks = This token lacks the permission { $right }.
azworkspace-connect-not-listed = This token does not work for the domain of { $host }. It lacks the permission { $right }, or the domain is in another account.
azworkspace-connect-site-not-there = { $host } is not on { $servers } yet.
azworkspace-connect-fix-name-source = Enter the folder, file or link of the website.
azworkspace-pageconnect-title = Connect
azworkspace-pageconnect-change = Change
azworkspace-pageconnect-token-saved = Cloudflare token saved
azworkspace-pageconnect-token-needs = Permissions: { $read } and { $edit }
azworkspace-pageconnect-key-saved = { $provider } key saved
azworkspace-pageconnect-new-key = New key
azworkspace-pageconnect-name-source = Enter source
azworkspace-pageconnect-replace-certificate = Replace certificate
azworkspace-pageconnect-server-old = { $server }: azproxy { $version } is too old
azworkspace-pageconnect-update-servers = Update servers
azworkspace-pageconnect-updating = Updating servers
azworkspace-pageconnect-need-host = Enter a host name and press Next.
azworkspace-pageconnect-need-token = Paste a token first.
azworkspace-pageconnect-need-servers = The servers are not ready yet.
azworkspace-busy-pageconnect-servers = Checking servers
azworkspace-pageconnect-run-token = Checking token permissions at Cloudflare
azworkspace-pageconnect-run-key = Checking the { $provider } key
azworkspace-pageconnect-run-records = Writing DNS records
azworkspace-pageconnect-run-resolves = Checking DNS for { $host }
azworkspace-pageconnect-run-resolves-again = Not in DNS yet: { $missing }. Checked again every few seconds.
azworkspace-pageconnect-run-send = Sending website to the servers
azworkspace-pageconnect-run-site = Checking website on the servers
azworkspace-pageconnect-run-certificate = Getting certificate from Let's Encrypt
azworkspace-pageconnect-did-token = { $zone } found
azworkspace-pageconnect-did-token-saved = { $zone } found. Saved on this computer.
azworkspace-pageconnect-did-token-unsaved = { $zone } found. Not saved: { $why }
azworkspace-pageconnect-did-key = The { $provider } key works
azworkspace-pageconnect-did-added = Added: { $records }.
azworkspace-pageconnect-did-removed = Removed: { $records }.
azworkspace-pageconnect-did-kept = Already there: { $records }.
azworkspace-pageconnect-did-resolves = { $host } points to { $addresses }
azworkspace-pageconnect-did-sent = The servers have the website now
azworkspace-pageconnect-did-replace = { $now }. Replaced: { $before }
azworkspace-sitecert-not-seen = Has a certificate, no answer over HTTPS
azworkspace-connect-cert-not-seen = { $server } holds a certificate that this computer cannot see: no answer over HTTPS.
azworkspace-connect-serves-unknown = { $servers } did not say whether { $host } is there: { $why }
azworkspace-pageconnect-updated-too = Will also be updated: { $servers }
azworkspace-pageconnect-replace-deletes = “Replace” deletes these records.

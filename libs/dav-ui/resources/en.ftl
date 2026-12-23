## Contacts and calendars from a server (libs/dav-ui)

azdav-accounts = Accounts
azdav-new = Add account
azdav-address = Address
azdav-password = Password
azdav-server = Server (optional)
azdav-app-password = { $name } needs an app-specific password.
azdav-continue = Continue
azdav-cancel = Cancel
azdav-add = Add
azdav-allow = Allow
azdav-send-there = Send password
azdav-searching = Looking for the server…
azdav-sync-now = Sync now
azdav-remove = Remove
azdav-remove-more = Remove…
azdav-remove-question = The account leaves this device. Nothing changes on the server.
azdav-remove-waiting = { $count ->
    [one] 1 change is not on the server yet and will be lost.
   *[other] { $count } changes are not on the server yet and will be lost.
}
azdav-discard = Discard these changes
azdav-shared = shared
azdav-read-only = read only
azdav-gone = no longer on the server

azdav-state-working = Syncing…
azdav-state-synced = Synced { $time }
azdav-state-paused = Paused. Last synced: { $time }
azdav-state-never = Not synced yet
azdav-state-offline = No connection. The next try is automatic.
azdav-state-busy = The server is busy. The next try is automatic.
azdav-state-login = The server does not accept the password.
azdav-enter-password = Enter password
azdav-save = Save
azdav-state-keyring = The password could not be read from the keychain.
azdav-state-gone = An entry of this list is no longer on the server. Its copy stays here.
azdav-state-other-host = The account has moved to { $host }. Remove it and add it again.
azdav-state-disk = The copy on this device cannot be written: { $why }
azdav-state-running = Another window is syncing.
azdav-waiting = { $count ->
    [one] 1 change waits to be sent.
   *[other] { $count } changes wait to be sent.
}
azdav-refused = { $count ->
    [one] The server did not accept 1 change.
   *[other] The server did not accept { $count } changes.
}
azdav-unusable = { $count ->
    [one] 1 entry cannot be read.
   *[other] { $count } entries cannot be read.
}
azdav-kept-both = { $count ->
    [one] 1 entry was changed here and on the server. Both versions were kept.
   *[other] { $count } entries were changed here and on the server. Both versions were kept.
}
azdav-changed-meanwhile = It was changed on the server in the meantime and was not deleted.
azdav-not-moved = It could not be moved.
azdav-other-program = Another program is changing the same entries. The next try starts by itself.
azdav-too-large = The entry is too large.
azdav-not-chosen = This list is not on this device any more.
azdav-copy-title = { $title } (my version)

azdav-trouble-address = Enter a mail address, or a name and a server.
azdav-trouble-server = This is not a server address.
azdav-trouble-not-encrypted = The address must start with https://.
azdav-trouble-not-offered = { $name } does not let other apps sync contacts and calendars with a password.
azdav-trouble-other-host = The server is { $host }. Send the password there?
azdav-trouble-old-encryption = { $host } uses an older encryption. Allow it for this server?
azdav-trouble-nothing = Nothing to sync was found in this account.
azdav-trouble-no-server = No server was found for { $domain }. Enter its address.
azdav-trouble-login = The address or the password is not correct.
azdav-trouble-login-kind = The server asks for a sign-in this app does not have ({ $kind }).
azdav-trouble-certificate = The certificate of the server is not valid.
azdav-trouble-offline = No connection to the server.
azdav-trouble-busy = The server is busy. Try again later.
azdav-trouble-twice = This account is already here.
azdav-trouble-keyring = The password could not be saved in the keychain.
azdav-trouble-strange = This is not a server for contacts and calendars ({ $why }).

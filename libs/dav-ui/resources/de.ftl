## Kontakte und Kalender von einem Server (libs/dav-ui)

azdav-accounts = Konten
azdav-new = Konto hinzufügen
azdav-address = Adresse
azdav-password = Kennwort
azdav-server = Server (optional)
azdav-app-password = { $name } verlangt ein app-spezifisches Kennwort.
azdav-continue = Weiter
azdav-cancel = Abbrechen
azdav-add = Hinzufügen
azdav-allow = Erlauben
azdav-send-there = Kennwort senden
azdav-searching = Server wird gesucht…
azdav-sync-now = Jetzt abgleichen
azdav-remove = Entfernen
azdav-remove-more = Entfernen…
azdav-remove-question = Das Konto wird von diesem Gerät entfernt. Auf dem Server ändert sich nichts.
azdav-remove-waiting = { $count ->
    [one] 1 Änderung ist noch nicht auf dem Server und geht verloren.
   *[other] { $count } Änderungen sind noch nicht auf dem Server und gehen verloren.
}
azdav-discard = Diese Änderungen verwerfen
azdav-shared = freigegeben
azdav-read-only = nur lesen
azdav-gone = nicht mehr auf dem Server

azdav-state-working = Wird abgeglichen…
azdav-state-synced = Abgeglichen: { $time }
azdav-state-paused = Pausiert. Zuletzt abgeglichen: { $time }
azdav-state-never = Noch nicht abgeglichen
azdav-state-offline = Keine Verbindung. Der nächste Versuch startet automatisch.
azdav-state-busy = Der Server ist ausgelastet. Der nächste Versuch startet automatisch.
azdav-state-login = Der Server nimmt das Kennwort nicht an.
azdav-enter-password = Kennwort eingeben
azdav-save = Speichern
azdav-state-keyring = Der Schlüsselbund des Systems hat das Kennwort nicht herausgegeben.
azdav-state-gone = Ein Eintrag dieser Liste ist nicht mehr auf dem Server. Seine Kopie bleibt hier.
azdav-state-other-host = Das Konto ist zu { $host } umgezogen. Entfernen Sie es und fügen Sie es neu hinzu.
azdav-state-disk = Die Kopie auf diesem Gerät kann nicht geschrieben werden: { $why }
azdav-state-running = Ein anderes Fenster gleicht gerade ab.
azdav-waiting = { $count ->
    [one] 1 Änderung wartet auf das Senden.
   *[other] { $count } Änderungen warten auf das Senden.
}
azdav-refused = { $count ->
    [one] Der Server hat 1 Änderung nicht angenommen.
   *[other] Der Server hat { $count } Änderungen nicht angenommen.
}
azdav-unusable = { $count ->
    [one] 1 Eintrag ist nicht lesbar.
   *[other] { $count } Einträge sind nicht lesbar.
}
azdav-kept-both = { $count ->
    [one] 1 Eintrag wurde hier und auf dem Server geändert. Beide Fassungen sind erhalten.
   *[other] { $count } Einträge wurden hier und auf dem Server geändert. Beide Fassungen sind erhalten.
}
azdav-changed-meanwhile = Der Eintrag wurde inzwischen auf dem Server geändert und nicht gelöscht.
azdav-not-moved = Das Verschieben ist nicht gelungen.
azdav-other-program = Ein anderes Programm ändert gerade dieselben Einträge. Der nächste Versuch startet automatisch.
azdav-too-large = Der Eintrag ist zu groß.
azdav-not-chosen = Diese Liste ist nicht mehr auf diesem Gerät.
azdav-copy-title = { $title } (meine Fassung)

azdav-trouble-address = Geben Sie eine E-Mail-Adresse ein, oder einen Namen und einen Server.
azdav-trouble-server = Das ist keine Serveradresse.
azdav-trouble-not-encrypted = Die Adresse muss mit https:// beginnen.
azdav-trouble-not-offered = { $name } erlaubt anderen Apps den Abgleich von Kontakten und Kalendern nicht per Kennwort.
azdav-trouble-other-host = Der Server ist { $host }. Kennwort dorthin senden?
azdav-trouble-old-encryption = { $host } verwendet eine ältere Verschlüsselung. Für diesen Server erlauben?
azdav-trouble-nothing = In diesem Konto wurde nichts zum Abgleichen gefunden.
azdav-trouble-no-server = Für { $domain } wurde kein Server gefunden. Geben Sie seine Adresse ein.
azdav-trouble-login = Die Adresse oder das Kennwort stimmt nicht.
azdav-trouble-login-kind = Der Server verlangt eine Anmeldung, die diese App nicht hat ({ $kind }).
azdav-trouble-certificate = Das Zertifikat des Servers ist nicht gültig.
azdav-trouble-offline = Keine Verbindung zum Server.
azdav-trouble-busy = Der Server ist ausgelastet. Versuchen Sie es später erneut.
azdav-trouble-twice = Dieses Konto ist schon hinzugefügt.
azdav-trouble-keyring = Der Schlüsselbund des Systems hat das Kennwort nicht gespeichert.
azdav-trouble-strange = Das ist kein Server für Kontakte und Kalender ({ $why }).

# The notices of a sealed room (azul-room-core): the meeting service's answers and what a room says went wrong.
# Every app that uses the rooms adds this resource to its own.

azmeet-room-mismatch = Der Besprechungsserver hat einen Raum gesendet, der nicht zu diesem Link passt.
azmeet-answer-unreadable = Der Besprechungsserver hat eine Antwort gesendet, die diese App nicht lesen kann.
azmeet-server-silent-short = Der Besprechungsserver antwortet nicht.
azmeet-room-ended = Dieser Raum ist beendet, oder der Link ist falsch.
azmeet-message-too-long = Diese Nachricht ist zu lang für den Besprechungsserver.
azmeet-link-wrong-room = Dieser Link öffnet diesen Raum nicht. Den Link noch einmal anfordern.
azmeet-room-not-encrypted = Dieser Raum stammt aus einer älteren Version ohne Ende-zu-Ende-Verschlüsselung; diese App kann nicht beitreten.
azmeet-room-full = Dieser Raum ist voll.
azmeet-another-room = Der Besprechungsserver hat einen anderen als den angeforderten Raum zurückgegeben.
azmeet-too-many-requests = Zu viele Anfragen aus diesem Netzwerk; die App versucht es gleich noch einmal.
azmeet-server-refused = Der Besprechungsserver antwortete { $status }.
azmeet-server-refused-code = Der Besprechungsserver antwortete { $status } ({ $code }).
azmeet-room-old = Dieser Raum stammt aus einer älteren Version ohne Ende-zu-Ende-Verschlüsselung und wird von dieser App nicht geöffnet.
azmeet-request-too-large = Diese Anfrage ({ $size } Byte) überschreitet das Limit des Besprechungsservers ({ $limit } Byte) und wurde nicht gesendet.
azmeet-request-too-large-service = Der Besprechungsserver hat die Anfrage als zu groß abgelehnt (Limit: { $limit } Byte).
azmeet-room-too-many-members = Dieser Raum hat { $members } Mitglieder und überschreitet das Serverlimit ({ $limit }); es kann kein neuer Raumschlüssel erstellt werden.
azmeet-room-full-limit = Dieser Raum ist voll (Limit: { $limit } Mitglieder).
azmeet-service-too-old = Dieser Besprechungsserver ist für diese App zu alt und kann ihre Schlüssel nicht speichern. Die Verwaltung bitten, ihn zu aktualisieren.

# Nachrichten, die nicht hinausgingen, und Geräte, die ein Raum nennt und die App nicht annimmt

azmeet-not-sent = Nicht gesendet
azmeet-not-sent-count = { $count ->
    [one] 1 Nachricht wurde nicht gesendet: Es kommen und gehen ständig Personen.
   *[other] { $count } Nachrichten wurden nicht gesendet: Es kommen und gehen ständig Personen.
 }
azmeet-not-sent-key = { $count ->
    [one] 1 Nachricht wurde nicht gesendet: Dem Besprechungsserver fehlt ihr Schlüssel.
   *[other] { $count } Nachrichten wurden nicht gesendet: Dem Besprechungsserver fehlt ihr Schlüssel.
 }
azmeet-send-again = Noch einmal senden
azmeet-messages-on-their-way = { $count ->
    [one] 1 Nachricht ist unterwegs
   *[other] { $count } Nachrichten sind unterwegs
 }
azmeet-messages-damaged = { $count ->
    [one] 1 Nachricht konnte nicht gelesen werden
   *[other] { $count } Nachrichten konnten nicht gelesen werden
 }
azmeet-own-record-refused = Andere Mitglieder können dieses Gerät nicht prüfen.
azmeet-own-record-missing = Der Besprechungsserver führt dieses Gerät nicht mehr.
azmeet-left-out-by = Diese Mitglieder nehmen dieses Gerät nicht an: { $names }.
azmeet-register-again = Neu anmelden
azmeet-not-accepted = Nicht angenommen
azmeet-not-accepted-signature = Signatur stimmt nicht
azmeet-not-accepted-old = Anmeldung ist veraltet
azmeet-not-accepted-unreadable = Anmeldung ist nicht lesbar
azmeet-not-accepted-keys = Schlüssel haben sich geändert
azmeet-not-accepted-not-let-in = Von keinem Mitglied eingelassen
azmeet-not-accepted-version = Andere App-Version

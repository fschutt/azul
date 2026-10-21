# Runbooks

Was zu tun ist, und wo in AzCtl. Jede Zeile nennt die Seite und, nach dem Schrägstrich, ihre
Unterseite oder ihren Knopf. Die vollständigen Befehle stehen in `iso/docs/RUNBOOKS.md`.

## Täglich

1. **Zustand**: Prüfen drücken. Grün heißt, alles ist in Ordnung; Gelb und Rot listen, was
   anzusehen ist, und die Abhilfe zu jeder Zeile.
2. **Alarme**: die offenen Alarme, jeder mit dem, was zu tun ist.
3. **Zustand / Reparatur & Ausgleich**: der Rückstand nach Priorität, die verbleibenden Bytes,
   die Restzeit.
4. **Server & Festplatten / Festplatten**: das Einbrennen jeder Platte, ihr SMART-Urteil und was
   zu ziehen ist.
5. **Protokolle / Ereignisse** seit 24 h, Stufe warn.
6. **Preise / Preisleiter**: die aktive Leiter und die Kapazitätsschranke je Stufe.

## Ein Alarm kam

Die Benachrichtigung in Discord oder dem zweiten Kanal nennt nur den Knoten oder Block und das
Problem. **Alarme** öffnen: der Alarm steht dort mit dem, was zu tun ist. Dann **Zustand**
(Prüfen) und **Zustand / Reparatur & Ausgleich**. Wartung, die alarmieren würde: 2 h stumm am
Alarm; Laut unter Stummschaltungen.

Die Alarme von Stufe 0: verlorene Chunks, eine Placement Group über eine Stunde bei 4 von 6,
eine tote Platte, eine externe Kopie im Rückstand, und die der Steuerung (ein Zertifikat, ein
Block-Geheimnis oder ein Knoten-Token läuft ab, Fehler des Token-Servers).

## Eine Platte stirbt oder macht Ärger

1. **Server & Festplatten / Festplatten**: das Urteil zur Platte, ihre SMART-Zähler, was der
   Knoten rät.
2. **Zustand / Reparatur & Ausgleich**: die Gruppen bei 4 oder 5 von 6 und die Zeit bis zur
   Heilung. Eine tote Platte heilt in den freien Platz der anderen Platten; nichts wartet auf
   eine neue.
3. Zum Tausch: **Server & Festplatten / Festplatten**, die Seriennummer in Ersetzen eingeben
   und drücken („ dead“ hinter die Seriennummer, wenn die Platte gestorben ist). Warten, bis die
   Platte „safe to remove“ sagt, ziehen, die neue Platte einsetzen.
4. Die neue Platte: **Server & Festplatten / Server hinzufügen**, Schritt 4, Bericht holen,
   dann Einbrennen bestätigen. Das Einbrennen dauert 3 bis 4 Tage (**Server & Festplatten /
   Festplatten** verfolgt es).
5. **Server & Festplatten / Karte**: Ausstehende Änderungen zeigt, was die neue Platte
   verschiebt; Anwenden veröffentlicht.

## Die freien Schächte füllen

Die Platten einsetzen; dann wie oben ab Schritt 4: ihr Einbrennen, und Anwenden auf der Karte.
Die Server verschieben die Shards im Hintergrund; **Server & Festplatten / Karte** / Ausgleich
verfolgt es.

## Reparatur, Scrub, Verdichtung

**Zustand / Reparatur & Ausgleich**: Jetzt reparieren läuft einen Durchgang mit voller
Geschwindigkeit; 4 h pausieren hält die Reparaturen vier Stunden an (Überblick, Scrub und
Zustand laufen weiter). **Zustand / Festplatten**: Tiefen-Scrub liest jeden Shard einer Platte;
Verdichten schreibt die Volumes einer Platte neu, während ihre Gruppen über die Parität lesen
(geplant, dann bestätigt); Abbrechen bringt die Platte sofort zurück.

## Schlüssel rotieren

**Schlüssel & Geheimnisse / Schlüssel**:

- Der Token-Master könnte geleakt sein (Schlüsselbund, Secrets-Repo, Token-Server): Rotieren.
  Der Plan zeigt die Generation und die Überlappung; jeder Knoten nimmt die neue binnen einer
  Abfrage an und die alte Generation gilt 13 Stunden weiter.
- Die Admin-Token könnten geleakt sein (ein Laptop): Alle rotieren, solange der Schlüsselbund
  die aktuellen noch hat. Ein Knoten, der nicht bestätigt, behält sein altes Token; erneut
  ausführen, wenn er antwortet.
- Turso könnte geleakt sein: nach der Master-Rotation Alle verankern, damit kein Knoten einer
  Generation folgt, für die jemand anders mit dem alten Master gebürgt hat.
- Vor dem 1. Januar: die Aussteller-Schlüssel des nächsten Jahres ausstellen, dann an den
  Token-Server verteilen.

**Schlüssel & Geheimnisse / Zertifikate**: der Erneuerungsjob; Einrichten installiert ihn auf
diesem Rechner. **Schlüssel & Geheimnisse / Knoten-Token**: die verbleibenden Tage je Knoten.

## Releases und Upgrades

**Releases**: Ausrollen nimmt erst den Kanarienvogel und dann einen Knoten nach dem anderen,
wartet auf jeden Bericht und die Einlaufzeit. Halt stoppt jeden Rollout bis zum Fortsetzen;
Zurückrollen bringt jeden Knoten auf die eingegebene Version. Ein falsches Release: Halt,
Zurückrollen, dann mit einer höheren Version vorwärts reparieren.

## Inhaltsmeldungen und öffentliche Links

**Kunden / Meldungen**: die offenen Meldungen; eine anklicken, die Begründung eingeben,
Entscheiden (mit „Link sperren“, wenn der Link aufhören muss). Eine Meldung per Post: Erfassen.
Gesperrte Links: **Kunden / Links**, Entsperren hebt eine auf.

## Ein gehackter Nutzer

**Kunden / Vorfälle**: die Laufwerks-ID eingeben, Anzeigen; seine Lockdowns,
Wiederherstellungen, Mitgliederänderungen, Widerrufe, Token-Wiederverwendung und
Knotenereignisse. Widerrufen trennt das Laufwerk (oder ein Mitglied) auf jedem Knoten bei
dessen nächster Abfrage.

## Rückbuchungen und SEPA-Rücklastschriften

**Kunden / Zahlungen**: die Rückgängigmachungen, offene zuerst. Eine anklicken: Annehmen bucht
den Verlust einer Periode; Mandat stoppen beendet die Periodentoken eines wiederholenden
Mandats. Ein Zahlungsereignis nennt nie ein Laufwerk: es gibt kein Laufwerk zu sperren.

## Behördenanfragen

**Kunden / Behörden**: eine Anfrage, die per Brief kam: Erfassen mit Behörde, Rechtsgrundlage,
Umfang und Frist (und Schweigegebot, wenn der Kunde nichts erfahren darf). Eine Anfrage
anklicken: was wir zu jeder ID ihres Umfangs halten; Entscheidung und Herausgegebenes eingeben,
Antworten. Nur herausgeben, was existiert: keine Namen, E-Mail-Adressen, IP-Logs oder
Verknüpfungen von Zahler und Laufwerk werden gespeichert. Keine Rechtsberatung.

## Die externe Kopie und Tursos Sicherung

Der Knoten kopiert jedes festgeschriebene Objekt und seine Metadaten-Schnappschüsse Minuten
später auf das externe Ziel; der Alarm „offsite-lag“ ruft, wenn es zurückfällt. **Kapazität &
Bestellungen / Buckets** zeigt das Kaltarchiv je Block. Die Turso-Sicherung und die Übung
laufen im Terminal (`azctl backup export --offsite`, `azctl backup drill`).

## Den Server verlieren

Einen neuen Server registrieren und booten (**Server & Festplatten / Server hinzufügen**, die
vier Schritte), dann im Terminal `azctl offsite restore --node <neuer Knoten> --wait`: jedes
lebende Objekt der Kopie geht durch den normalen Schreibpfad des neuen Servers. Objekte, die
innerhalb des Rückstands des Kopierers geschrieben wurden, sind verloren.

## Über einen Server hinauswachsen

**Server & Festplatten / Server hinzufügen** für jeden neuen Server in seinem Rechenzentrum;
die Kartenregel im Terminal (`azctl map rule`); **Server & Festplatten / Karte**: Ausstehende
Änderungen, Anwenden. Leeren und Entfernen an der Zeile eines Servers nehmen ihn heraus.

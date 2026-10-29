# Was passieren kann

Die Ausfälle, was von selbst geschieht und was Sie tun.

| Was | Was passiert | Was Sie tun |
|---|---|---|
| Die Steuerdatenbank (Turso) ist ausgefallen | Die Server arbeiten aus ihrem Zwischenspeicher; Schreiben stoppt nach 24 Stunden ohne Auffrischung. | Am ersten Tag nichts. Zustand / Prüfen liest die Server direkt. |
| Die Steuerdatenbank ist verloren oder beschädigt, und Turso kann sie nicht zurückholen | Die Server arbeiten 24 Stunden aus ihrem Zwischenspeicher, dann stoppt das Schreiben. | Runbooks / Die Steuerdatenbank ist verloren oder beschädigt: eine neue Datenbank unter dem alten Namen, gefüllt aus der neuesten Sicherung. Was nach dieser Sicherung geschah, ist verloren. |
| Cloudflare ist ausgefallen | Namen lösen sich nicht mehr auf, sobald die Zwischenspeicher ablaufen; die Apps nutzen die Serveradressen, die sie sich gemerkt haben; der Alarmdienst steht (der Totmannschalter löst einen Alarm aus); der Token-Server ist aus, Zugang hält noch 6 bis 12 Stunden. | Nichts sofort. Hält es an, läuft der Token-Server auf einem eigenen Server. |
| Der Anbieter des Servers sperrt das Konto, oder der Server ist verloren | Nichts arbeitet, bis ein neuer Server läuft; die externe Kopie bei einem anderen Anbieter hält die verschlüsselten Daten und die Metadaten-Schnappschüsse. | Runbooks / Den Server verlieren. |
| Ein Release ist falsch | Die Server führen es aus. | Releases: Anhalten, dann Zurückrollen; mit einer höheren Version beheben. |
| Ein Update eines Cloud-Dienstes ist falsch | Der Token-Server oder der Wächter verhält sich nach einem Deploy falsch. | Runbooks / Ein Update eines Cloud-Dienstes ist falsch: zurück zum Build davor, dann vorwärts beheben. |
| Ein Alarm im Chat oder im zweiten Kanal | Die Meldung nennt den Server oder Block und das Problem. | Alarme: Was zu tun ist, steht bei jedem; dann Zustand / Prüfen und Reparaturen und Datenumzüge. |
| Lange kein Alarm, und der Totmannschalter sagt, der Alarmdienst sei aus | Sein Zeitplan, sein Worker, sein Datenbank-Token oder die Steuerdatenbank ist weg, oder kein Kanal nimmt Meldungen an. | Alarme zeigt, was der Alarmdienst senden würde; das Protokoll seines Workers steht im Cloudflare-Dashboard (Workers & Pages > der Worker > Logs). |
| Eine Festplatte fällt aus | Die Gruppen, die sie hielt, lesen aus den anderen Teilen und heilen in den freien Platz der anderen Festplatten. | Runbooks / Eine Festplatte stirbt. |
| Eine Gruppe ist seit über einer Stunde ohne Reserveteil | Der Alarm „Keine Reserve mehr“ geht hinaus: Ein weiteres verlorenes Teil würde Daten verlieren. | Zustand / Reparaturen und Datenumzüge: Jetzt reparieren; die Festplatten dieser Gruppe ansehen. |
| Chunks sind verloren | Der Alarm „Daten verloren“ geht hinaus: Ein Objekt lässt sich nicht lesen. | Kapazität / Buckets: das Kaltarchiv, und Aus der externen Kopie reparieren mit dem Server, dem Bucket und dem Objektschlüssel, die der Alarm nennt. |
| Die externe Kopie fällt zurück | Der Alarm „Externe Kopie im Rückstand“ geht hinaus. | Netzwerk / Prüfungen für die Erreichbarkeit der Kopie; das Protokoll des Servers unter Protokolle / Server-Protokoll. |
| Ein Zertifikat, ein Block-Geheimnis oder das Datenbank-Token eines Servers läuft ab | Der Alarmdienst warnt 14, 30 und 5 Tage vorher; der Token-Server erneuert sie von selbst. | Schlüssel & Geheimnisse: Zertifikate (Erneuerung einplanen), Schlüssel (die Block-Geheimnisse), die Datenbank-Tokens der Server. |
| Der Token-Server meldet Fehler | Der Alarm „Fehler im Token-Server“ geht hinaus. | Sein Protokoll steht im Cloudflare-Dashboard (Workers & Pages > der Token-Server > Logs). |
| Ein Server lehnt eine Zeile ab | Die Ereignisse des Servers sagen „row refused“: Eine Zeile wurde in der Steuerdatenbank geändert oder noch nicht signiert. | Schlüssel & Geheimnisse / Schlüssel: Alle binden signiert die Zeilen, die eine gehaltene Generation signiert hat. Signieren Sie nie eine Zeile, die Sie nicht geschrieben haben. |

## Was sich von selbst erneuert

| Was | Endet | Erneuert durch | Beobachten |
|---|---|---|---|
| Das eigene Zertifikat jedes Servers | 90 Tage | den Token-Server, nach zwei Dritteln seiner Laufzeit | Schlüssel & Geheimnisse / Zertifikate |
| Die Datenbank-Tokens der Server | 30 Tage | den Token-Server, 10 Tage vorher | Schlüssel & Geheimnisse / Datenbank-Tokens |
| Block-Geheimnisse (die Zeiträume der Zugangsdaten) | 30-Tage-Zeiträume | den Token-Server, der nächste Zeitraum vorab versiegelt | Schlüssel & Geheimnisse / Schlüssel |
| Die Schlüssel für bezahlte Zeiträume eines Jahres | 31. Dezember | Sie, vor dem neuen Jahr: Schlüssel & Geheimnisse / Schlüssel, Ausstellen | Schlüssel & Geheimnisse / Schlüssel |

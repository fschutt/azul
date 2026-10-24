# Was passieren kann

Die Ausfälle, was von selbst geschieht, und was du tust.

| Was | Was passiert | Was du tust |
|---|---|---|
| Turso ist aus | Die Knoten bedienen aus ihrem Steuerungs-Cache; Schreiben stoppt nach 24 Stunden ohne Auffrischung. | Am ersten Tag nichts. Zustand / Prüfen liest die Server direkt. |
| Cloudflare ist aus | Namen lösen nicht mehr auf, sobald die Caches ablaufen; die Apps nutzen ihre gemerkten Knoten-IPs; der Wächter steht (healthchecks.io ruft); der Token-Server ist aus, Zugangsdaten halten 6 bis 12 Stunden. | Nichts sofort. Dauert es länger, läuft der Token-Server nativ auf einer VM. |
| Der Anbieter des Servers sperrt das Konto, oder der Server ist verloren | Nichts bedient, bis ein neuer Server läuft; die externe Kopie bei einem anderen Anbieter hält den Geheimtext und die Metadaten-Schnappschüsse. | Runbooks: Den Server verlieren. |
| Ein Release ist falsch | Die Knoten führen es aus. | Releases: Halt, dann Zurückrollen; mit einer höheren Version vorwärts reparieren. |
| Ein Alarm in Discord oder dem zweiten Kanal | Die Benachrichtigung nennt den Knoten oder Server und das Problem. | Alarme: was zu tun ist, steht bei jedem; dann Zustand / Prüfen und Reparatur & Ausgleich. |
| Lange kein Alarm, healthchecks.io sagt, der Wächter sei aus | Der Cron, der Worker, sein Turso-Token oder Turso ist weg, oder kein Kanal nimmt Benachrichtigungen. | Alarme zeigt, was der Wächter melden würde; das Protokoll seines Workers ist das von Cloudflare (`npx wrangler tail --env live` im Ordner des Wächters). |
| Eine Platte fällt aus | Die Gruppen, die sie hielt, lesen aus den anderen Shards und heilen in den freien Platz der anderen Platten. | Runbooks: Eine Platte stirbt. |
| Eine Placement Group ist über eine Stunde bei 4 von 6 | Der Alarm „pg-at-risk“ ruft: ein weiterer verlorener Shard würde Daten verlieren. | Zustand / Reparatur & Ausgleich: Jetzt reparieren; die Platten dieser Gruppe ansehen. |
| Chunks sind verloren | Der Alarm „chunks-lost“ ruft: ein Objekt lässt sich nicht lesen. | Kapazität / Buckets: das Kaltarchiv, und Aus der Off-site-Kopie reparieren mit dem Knoten, dem Bucket und dem Objekt-Schlüssel, die der Alarm nennt. |
| Die externe Kopie fällt zurück | Der Alarm „offsite-lag“ ruft. | Netzwerk / Prüfungen für die Erreichbarkeit des Ziels; das Log des Knotens unter Protokolle / Knoten-Log. |
| Ein Zertifikat, ein Block-Geheimnis oder ein Knoten-Token läuft ab | Der Wächter ruft 14, 30 und 5 Tage vorher; der Cron des Token-Servers erneuert sie von selbst. | Schlüssel & Geheimnisse: Zertifikate (Erneuerung einrichten), Schlüssel (die Block-Geheimnisse), Knoten-Token. |
| Der Token-Server meldet Fehler | Der Wächter ruft „token-server-errors“. | Im Terminal: `wrangler tail --env live`. |
| Eine Zeile, die ein Knoten ablehnt | Die Ereignisse des Knotens sagen „row refused“: eine Zeile wurde in Turso geändert oder noch nicht signiert. | Schlüssel & Geheimnisse / Schlüssel: Alle verankern signiert die Zeilen, die eine gehaltene Generation signiert hat. Nie eine Zeile signieren, die du nicht geschrieben hast. |

## Was sich von selbst erneuert

| Was | Endet | Erneuert durch | Beobachten |
|---|---|---|---|
| Das eigene Zertifikat jedes Knotens | 90 Tage | den Cron des Token-Servers, bei zwei Dritteln seiner Laufzeit | Schlüssel & Geheimnisse / Zertifikate |
| Die Turso-Token der Knoten | 30 Tage | den Cron des Token-Servers, 10 Tage vorher | Schlüssel & Geheimnisse / Knoten-Token |
| Block-Geheimnisse (die Epochen der Zugangsdaten) | 30-Tage-Epochen | den Cron des Token-Servers, die nächste Epoche vorab versiegelt | Schlüssel & Geheimnisse / Schlüssel |
| Die Aussteller-Schlüssel eines Jahres | 31. Dezember | dich, vor dem neuen Jahr: Schlüssel & Geheimnisse / Schlüssel, Ausstellen | Schlüssel & Geheimnisse / Schlüssel |

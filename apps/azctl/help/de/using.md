# AzCtl benutzen

AzCtl ist die Operator-Konsole von Azlin. azctl ist eingebaut: jede Seite führt denselben Code
aus wie azctl auf der Kommandozeile, in diesem Fenster, und zeigt, was er antwortet. AzCtl
erreicht die Server und die Steuerdatenbank also selbst, mit denselben Rechten und Prüfungen
wie azctl.

## Die Regel: planen, bestätigen, ausführen

Alles, was Geld kostet, etwas löscht oder die Flotte ändert, wird **erst geplant**: der Knopf
zeigt den Plan in einem Fenster mit seinen Schritten. Nichts passiert, bis Sie **Bestätigen**
drücken; **Abbrechen** oder Escape führt nichts aus. Der Bestätigen-Knopf ist rot, wenn die
Aktion Geld kostet, sich nicht rückgängig machen lässt oder gegen die Live-Umgebung läuft.

Ein gewöhnlicher Knopf (Prüfen, Starten, Anzeigen, Aktualisieren) liest nur, oder führt etwas
aus, das von sich aus nichts ändert.

## Die Seitenleiste

Die Seiten stehen in Gruppen: Übersicht; Infrastruktur (Server & Festplatten, Netzwerk,
Kapazität); Kunden & Geld (Kunden, Preise, Finanzen (Deutschland)); Software (Images, Releases);
Sicherheit (Schlüssel & Geheimnisse); Betrieb (Zustand, Alarme, Protokolle, Runbooks); dann
Einrichtung, Einstellungen und Hilfe. Die Unterseiten jeder Seite stehen immer unter ihrer Zeile,
so bleibt die Seitenleiste, wie sie ist, welche Seite Sie auch öffnen. Die Tasten Mod+1 bis Mod+0
öffnen die ersten zehn Seiten, F5 aktualisiert, Mod+, öffnet die Einstellungen, F1 die
Tastenkürzel.

Eine Zahl an einer Zeile heißt: dort wartet etwas - offene Alarme auf der Übersicht,
offene Alarme unter Alarme, offene Meldungen oder überfällige Anfragen unter Kunden. Ein rotes
**!** heißt, die Daten der Seite ließen sich nicht holen; die Seite sagt warum.

## Die Umgebung

Der Schalter oben in der Seitenleiste, neben den Knöpfen des Fensters, wählt die Umgebung, mit
der jede Seite arbeitet: **dev** ist die lokale Testumgebung auf diesem Computer, die anderen
sind echte Server mit eigener Steuerdatenbank. Auf live steht überall **LIVE** in Rot, wo eine
Aktion die Flotte erreichen kann.

## Die lokale Umgebung

Die Leuchte in der Seitenleiste zeigt die lokale Testumgebung auf diesem Computer: Starten
bringt sie so hoch, wie zuletzt auf ihrer Seite gewählt, Stoppen beendet sie. Die Seite Lokale Umgebung hat ihre Prozesse
und Logs, ihre Zugangsdaten und Testlaufwerke, und den Schalter, der jede Azlin-App auf diesem
Computer auf sie richtet.

## Tooltips und die (i)-Symbole

Lassen Sie den Mauszeiger einen Moment auf einem Knopf ruhen, und ein Tooltip sagt in einem Satz,
was ein Klick tut. Ein (i) neben einem Titel oder einem Bedienelement erklärt mehr: was die Karte
zeigt, was eine Zahl bedeutet und warum sie wichtig ist.

## azctl ist eingebaut

AzCtl hat azctl in sich: jeder Befehl einer Seite läuft in AzCtl selbst, also gibt es nichts
zu installieren, zu suchen oder einzutippen. Ein Befehl, der weiterlaufen muss, wenn seine
Seite fertig ist (die Server der lokalen Umgebung, eine geplante Sicherung), läuft ebenfalls
als AzCtl.

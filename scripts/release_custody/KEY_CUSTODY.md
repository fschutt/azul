# Der Signierschlüssel in drei Teilen

(English below.) Mit dem Schlüssel `1a9e268c…` sind alle Azlin-Programme und Listen signiert. Er liegt nur im Schlüsselbund eines Macs. Drei Teile
sind die Kopie: **zwei beliebige Teile ergeben den Schlüssel, ein Teil allein verrät nichts** (nur, dass es ihn gibt).

## So geht es (geschätzt 30 Minuten mit zwei Blättern von Hand und einem USB-Stick, 20 Minuten mit einem Netzwerkdrucker)

1. Schalten Sie FileVault ein: Systemeinstellungen, Datenschutz & Sicherheit, FileVault. Ohne FileVault kann ein Dieb die Platte des Macs lesen.
2. Legen Sie drei Umschläge bereit, beschriftet mit 1, 2, 3 und dem Datum, dazu Papier, Stift und einen leeren USB-Stick (exFAT oder FAT).
3. Sie sind allein. Kein Anruf, kein geteilter Bildschirm. Kein Foto von einem Teil: Fotos landen in der Cloud.
4. Öffnen Sie ein neues Fenster der App **Terminal** und geben Sie ein: `bash ORDNER/release_key_split.sh` (ORDNER ist der Ordner dieser Anleitung)
5. Wählen Sie für jeden Teil **1** von Hand abschreiben, **2** drucken (höchstens ein Teil) oder **3** USB-Stick. Jeder Teil bekommt ein eigenes Blatt oder
   einen eigenen Stick. Das Programm liest jeden Teil zurück; einen abgeschriebenen tippen Sie einmal ein. **Zwei Teile müssen auf Papier sein**: Ein Stick kann
   nach einigen Jahren leer sein.
6. Fertig ist es, wenn **GOOD** dort steht. Kleben Sie dann die Umschläge zu und bringen Sie sie an drei Orte: **1** zu Hause, **2** Bankschließfach oder
   Safe, **3** eine Person, der Sie vertrauen. Nie zwei an einem Ort.

Steht am Ende **NOT FINISHED**, oder haben Sie **GOOD** nicht gesehen: Vernichten Sie alles aus diesem Lauf und fangen Sie neu an. Der Schlüssel im Mac bleibt, wie er ist.

## Welche Fenster macOS zeigen kann

| Wann | Frage (sinngemäß) | Antwort |
|---|---|---|
| Schlüssel lesen (split) oder speichern (restore), meist gar nicht | „security“ möchte den Schlüsselbund „Anmeldung“ oder den Eintrag `azlin-release-signing-key-suite3` benutzen, bis zu zweimal | Ihr Anmeldepasswort dieses Macs, „Erlauben“ |
| Erster Stick | „Terminal“ möchte auf Dateien auf einem Wechselmedium zugreifen | OK |
| Kamera gewählt | „Terminal“ möchte auf die Kamera zugreifen | OK |
| Drucken gewählt | „Terminal“ möchte Geräte im lokalen Netzwerk finden | Erlauben |
| Android-Schlüssel sichern oder wiederherstellen, jedes Mal | „security“ möchte `azlin-android-signing-key` benutzen | Ihr Anmeldepasswort dieses Macs, „Erlauben“, **nie „Immer erlauben“** |
| Neuer Mac, erster Start | Befehlszeilen-Entwicklerwerkzeuge installieren | Installieren, dann neu starten |

Jede andere Frage nach einem Passwort: Abbrechen.

## Der Android-Schlüssel

Er braucht keine eigenen Blätter. Eine verschlüsselte Datei genügt: **zwei Teile öffnen sie, allein verrät sie nichts**. Dieser Schlüssel lässt sich nie wechseln.

- **Zuerst** einmal das Programm `azlin_keybox` bauen, in den Azlin-Quellen: `cargo build --release --locked -p azlin-crypto --features os-rng --example azlin_sign --example azlin_verify --example azlin_keybox`.
  PROGRAMME ist unten der volle Pfad des Ordners `target/release/examples`.
- **Sichern:** `bash ORDNER/release_key_android.sh backup DATEI --bin PROGRAMME`, mit zwei Teilen, die Sie behalten. Kopieren Sie die Datei auf zwei USB-Sticks
  an zwei Orten, nicht in ein Git-Repository: Dort lässt sich eine Kopie nicht mehr vernichten. Veröffentlichen Sie keine Android-App, bevor es diese Datei gibt.
- **Prüfen:** `bash ORDNER/release_key_check.sh DATEI --bin PROGRAMME`. **Wiederherstellen:** `bash ORDNER/release_key_android.sh restore DATEI --bin PROGRAMME`.
- **Nach drei neuen Teilen** öffnen nur die alten Teile die alte Datei. Sichern Sie neu, mit zwei **neuen** Teilen; der Satz in der GOOD-Zeile muss der auf den
  neuen Blättern sein. Erst dann vernichten Sie alles, was nicht den neuen Satz trägt: die alten Teile und jede Kopie der alten Datei.
- Ein Teil, der Signierschlüssel aus diesem Mac und die Datei ergeben den Android-Schlüssel auch. Teil 1 und der USB-Stick liegen darum nicht beim Mac.

## Später

| Was ist passiert? | Was tun Sie? |
|---|---|
| Ein Jahr ist um | Holen Sie zwei Teile selbst, jedes Jahr ein anderes Paar: `bash ORDNER/release_key_check.sh`, mit der Android-Datei `bash ORDNER/release_key_check.sh DATEI --bin PROGRAMME`. Es speichert nichts. Am selben Tag zurückbringen. Nie schicken, vorlesen oder fotografieren lassen. |
| Ein Teil ist weg | Der Finder kann damit allein nichts anfangen. Machen Sie drei neue Teile und damit die Android-Datei neu. **Erst wenn beide Male GOOD da steht**, vernichten Sie die zwei alten Teile, die den Schlüssel weiterhin ergeben, und jede Kopie der alten Datei. Ist auch der Mac weg: zuerst wiederherstellen. |
| Zwei Teile sind weg | Wer beide hat, hat den Signierschlüssel, und mit der Android-Datei auch den Android-Schlüssel, der sich nicht wechseln lässt. Machen Sie **noch heute** drei neue Teile und damit die Android-Datei neu. Erst wenn beide Male GOOD da steht, vernichten Sie den letzten alten Teil und jede Kopie der alten Datei. Wechseln Sie dann den Signierschlüssel. Ist auch der Mac weg: nichts vernichten, die Teile suchen. |
| Der Mac ist kaputt | Neuer Mac, siehe unten. |
| Der Mac ist gestohlen | **Sofort** die Zugänge zu Cloudflare und GitHub sperren: Ohne sie kann der Dieb nichts verteilen. Dann auf einem neuen Mac wiederherstellen, dann den Schlüssel wechseln. |

**Neuer Mac:** 1. `xcode-select --install`. 2. Rust installieren (rustup.rs). 3. Die Azlin-Quellen holen (github.com/fschutt/azul). 4. Darin:
`cargo build --release --locked -p azlin-crypto --features os-rng --example azlin_sign --example azlin_verify --example azlin_keybox`.
5. `bash scripts/release_custody/release_key_restore.sh --bin target/release/examples` mit zwei Teilen.
6. `bash scripts/release_custody/release_key_android.sh restore DATEI --bin target/release/examples` mit denselben Teilen.

**Schlüssel wechseln:** Dafür gibt es noch kein Programm. Jedes installierte Programm kennt nur diesen einen Schlüssel; nach einem Wechsel muss jeder neu
installieren (install.sh). Für die Apps ändert das der Wurzelschlüssel, sobald er gemacht ist: `ROOT_KEY.md`.

## Gut zu wissen

- **Drucken:** Die Seite geht aus dem Speicher direkt an einen Netzwerkdrucker (`ipps://`), verschlüsselt. Ein Drucker kann nicht beweisen, wer er ist, und
  manche behalten Seiten: darum nur ein Teil, und danach ausschalten. Kein Drucker im Büro oder Laden. Ein USB-Drucker geht hier nicht.
- **Die Warteschlange von macOS** wird nicht benutzt. Sie schreibt jede Seite unverschlüsselt nach `/private/var/spool/cups` und behält sie einen Tag. Haben Sie einen
  Teil doch so gedruckt: `cancel -a -x` löscht die Aufträge samt Dateien.
- **Abbrechen:** Ctrl-C oder das Fenster schließen leert den Bildschirm. Das Programm endet auch nach 20 Minuten ohne Taste und wenn der Mac geschlafen hat.
- **Ohne das Programm:** Auf der gedruckten Seite und oben in `release_key_custody.py` steht, wie man die Teile zusammenrechnet.

---

# The signing key in three parts

The key `1a9e268c…` signs every Azlin program and list. It exists only in the keychain of one Mac. Three parts are the copy: **any two parts restore the
key, one part alone reveals nothing** (only that the key exists).

## Making the parts (estimated: 30 minutes with two sheets by hand and one USB stick, 20 minutes with a network printer)

1. Turn on FileVault: System Settings, Privacy & Security, FileVault. Without it a thief can read the disk of the Mac.
2. Have three envelopes ready, marked 1, 2, 3 and with the date, and paper, a pen and an empty USB stick (exFAT or FAT).
3. Be alone. No call, no shared screen. No photo of a part: photos go to the cloud.
4. Open a new window of the app **Terminal** and type: `bash FOLDER/release_key_split.sh` (FOLDER is the folder of this guide)
5. Choose for each part **1** write it down by hand, **2** print it (one part at most) or **3** USB stick. Every part gets its own sheet or its own stick.
   The program reads every part back; one that you wrote down you type once. **Two parts have to be on paper**: a stick can be empty after some years.
6. You are done when it says **GOOD**. Close the envelopes then and take them to three places: **1** at home, **2** a bank box or a safe, **3** a person you
   trust. Never two in one place.

If it ends with **NOT FINISHED**, or you did not see **GOOD**: destroy everything of this run and start again. The key in the Mac stays as it is.

## Questions macOS may ask

| When | Question (roughly) | Answer |
|---|---|---|
| Reading the key (split) or storing it (restore), mostly not at all | "security" wants to use the "login" keychain or the entry `azlin-release-signing-key-suite3`, up to twice | your login password of this Mac, "Allow" |
| First stick | "Terminal" would like to access files on a removable volume | OK |
| Camera chosen | "Terminal" would like to access the camera | OK |
| Printing chosen | "Terminal" would like to find devices on your local network | Allow |
| Backing up or restoring the Android key, each time | "security" wants to use `azlin-android-signing-key` | your login password of this Mac, "Allow", **never "Always Allow"** |
| New Mac, first start | install the command line developer tools | Install, then start again |

Any other question for a password: cancel.

## The Android key

It needs no sheets of its own. One encrypted file is enough: **two parts open it, alone it reveals nothing**. This key can never be changed.

- **First**, once, build the program `azlin_keybox` in the Azlin sources: `cargo build --release --locked -p azlin-crypto --features os-rng --example azlin_sign --example azlin_verify --example azlin_keybox`.
  Below, PROGRAMS is the full path of the folder `target/release/examples`.
- **Back up:** `bash FOLDER/release_key_android.sh backup FILE --bin PROGRAMS`, with two parts that you keep. Copy the file to two USB sticks in two places, not into
  a Git repository: a copy there can never be destroyed. Publish no Android app before this file exists.
- **Test:** `bash FOLDER/release_key_check.sh FILE --bin PROGRAMS`. **Restore:** `bash FOLDER/release_key_android.sh restore FILE --bin PROGRAMS`.
- **After three new parts** only the old parts open the old file. Back up again, with two **new** parts; the set in the GOOD line has to be the one on the new sheets.
  Only then destroy everything that is not of the new set: the old parts and every copy of the old file.
- One part, the signing key of this Mac and the file give the Android key as well. So keep neither part 1 nor the USB stick with the Mac.

## Later

| What happened? | What to do |
|---|---|
| A year has passed | Fetch two parts yourself, another pair each year: `bash FOLDER/release_key_check.sh`, with the Android file `bash FOLDER/release_key_check.sh FILE --bin PROGRAMS`. It stores nothing. Bring them back the same day. Never have a part sent, read out or photographed. |
| One part is lost | The finder can do nothing with it alone. Make three new parts, and with them the Android file again. **Only when both say GOOD**, destroy the two old parts, which still give the key, and every copy of the old file. If the Mac is gone too: restore first. |
| Two parts are lost | Whoever has both has the signing key, and with the Android file the Android key too, which cannot be changed. Make three new parts **today**, and with them the Android file again. Only when both say GOOD, destroy the last old part and every copy of the old file. Then change the signing key. If the Mac is gone too: destroy nothing, look for the parts. |
| The Mac is broken | New Mac, see below. |
| The Mac is stolen | Lock the Cloudflare and GitHub accounts **at once**: without them the thief cannot distribute anything. Then restore on a new Mac, then change the key. |

**New Mac:** 1. `xcode-select --install`. 2. Install Rust (rustup.rs). 3. Get the Azlin sources (github.com/fschutt/azul). 4. In them:
`cargo build --release --locked -p azlin-crypto --features os-rng --example azlin_sign --example azlin_verify --example azlin_keybox`.
5. `bash scripts/release_custody/release_key_restore.sh --bin target/release/examples` with two parts.
6. `bash scripts/release_custody/release_key_android.sh restore FILE --bin target/release/examples` with the same parts.

**Changing the key:** there is no program for it yet. Every installed program knows this one key only; after a change everybody has to install again
(install.sh). For the apps the root key changes that once it is made: `ROOT_KEY.md`.

## Good to know

- **Printing:** the page goes from memory straight to a network printer (`ipps://`), encrypted. A printer cannot prove who it is, and some keep pages:
  therefore one part only, and switch it off afterwards. No printer in an office or a shop. A USB printer does not work here.
- **The print queue of macOS** is not used. It writes every page unencrypted to `/private/var/spool/cups` and keeps it for a day. If you printed a part that way
  after all: `cancel -a -x` deletes the jobs and their files.
- **Stopping:** Ctrl-C or closing the window clears the screen. The program also ends after 20 minutes without a key and when the Mac was asleep.
- **Without the program:** the printed page and the top of `release_key_custody.py` say how the parts are joined.

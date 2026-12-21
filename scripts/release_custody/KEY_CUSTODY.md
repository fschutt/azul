# Der Signierschlüssel in drei Teilen

Mit dem Schlüssel `1a9e268c…` sind alle Azlin-Programme und Listen signiert. Er liegt nur im Schlüsselbund eines Macs. Die drei Teile
sind die Kopie dafür: **zwei beliebige Teile ergeben den Schlüssel, ein Teil allein verrät nichts** (nur, dass es ihn gibt).

## So geht es (15 Minuten mit Drucker, etwa 30 von Hand)

1. Legen Sie drei Umschläge bereit und beschriften Sie sie mit 1, 2 und 3. Dazu Papier und Stift.
2. Sie sind allein. Kein Anruf, kein geteilter Bildschirm. Das Telefon bleibt weg: kein Foto von einem Teil, denn Fotos landen in der Cloud.
3. Öffnen Sie ein neues Fenster der App **Terminal** und geben Sie ein: `bash scripts/release_custody/release_key_split.sh`
4. Wählen Sie für jeden Teil: **1** drucken, **2** vom Bildschirm abschreiben, **3** USB-Stick. Jeder Teil kommt auf ein eigenes Blatt oder einen
   eigenen Stick und sofort in seinen Umschlag. Papier hält am längsten; ein Stick kann nach einigen Jahren leer sein, nehmen Sie ihn nur zusätzlich.
5. Am Ende startet der Test. Geben Sie alle drei Teile ein (tippen, Kamera oder Stick). Fertig ist es erst, wenn dort **GOOD** steht.
6. Bringen Sie die Teile an drei Orte: **1** zu Hause, **2** Bankschließfach oder Safe, **3** eine Person, der Sie vertrauen. Nie zwei an einem Ort.

Bricht etwas ab: Vernichten Sie die Teile aus diesem Lauf und fangen Sie neu an.

## Später

| Was ist passiert? | Was tun Sie? |
|---|---|
| Ein Jahr ist um | `release_key_check.sh` mit zwei Teilen, jedes Jahr einem anderen Paar. Es speichert nichts. |
| Ein Teil ist weg | Der Finder kann damit nichts anfangen. Machen Sie drei neue Teile und **vernichten Sie die zwei alten**: Zwei alte Teile ergeben den Schlüssel weiterhin. |
| Zwei Teile sind weg | Wechseln Sie den Schlüssel (unten). |
| Der Mac ist kaputt | Neuer Mac: `release_key_restore.sh` mit zwei Teilen. |
| Der Mac ist gestohlen | Erst wiederherstellen wie oben, dann den Schlüssel wechseln: Den Schlüsselbund schützt nur Ihr Anmeldepasswort. Sperren Sie auch die Zugänge zu Cloudflare und GitHub. Mit eingeschaltetem FileVault kommt der Dieb nicht an die Platte. |

**Schlüssel wechseln:** Heute kennt jedes installierte Programm nur diesen einen Schlüssel. Nach einem Wechsel muss jeder neu installieren (install.sh).
Der Vorschlag für einen Wechsel ohne Neuinstallation steht in `NEXT_KEY.md`.

---

# The signing key in three parts

The key `1a9e268c…` signs every Azlin program and list. It exists only in the keychain of one Mac. The three parts are its copy: **any two parts
restore the key, one part alone reveals nothing** (only that the key exists).

## Making the parts (15 minutes with a printer, about 30 by hand)

1. Take three envelopes and mark them 1, 2 and 3. Have paper and a pen ready.
2. Be alone. No call, no shared screen. Keep the phone away: no photo of a part, because photos go to the cloud.
3. Open a new window of the app **Terminal** and type: `bash scripts/release_custody/release_key_split.sh`
4. Choose for each part: **1** print, **2** write it down from the screen, **3** USB stick. Every part gets its own sheet or its own stick, and goes
   into its envelope at once. Paper lasts longest; a stick can be empty after some years, so use one only in addition.
5. The test starts at the end. Enter all three parts (type, camera or stick). You are done when it says **GOOD**.
6. Take the parts to three places: **1** at home, **2** a bank box or a safe, **3** a person you trust. Never two in one place.

If something stops halfway: destroy the parts of this run and start again.

## Later

| What happened? | What to do |
|---|---|
| A year has passed | `release_key_check.sh` with two parts, another pair each year. It stores nothing. |
| One part is lost | The finder can do nothing with it. Make three new parts and **destroy the two old ones**: two old parts still give the key. |
| Two parts are lost | Change the key (below). |
| The Mac is broken | New Mac: `release_key_restore.sh` with two parts. |
| The Mac is stolen | Restore as above, then change the key: only your login password protects the keychain. Lock the Cloudflare and GitHub accounts too. With FileVault on, the thief cannot read the disk. |

**Changing the key:** today every installed program knows this one key only. After a change everybody has to install again (install.sh). `NEXT_KEY.md`
proposes a change without that.

## Good to know

- **Printing.** The page goes from memory over TLS straight to a network printer (`ipps://`). The print queue of macOS is not used, because it
  writes the page in clear to `/private/var/spool/cups` and keeps it for a day after printing. If you ever print a part another way: `cancel -a -x` deletes the
  jobs and their files; an SSD may keep the old blocks, which FileVault makes unreadable. The printer itself may keep the last page: switch it off
  afterwards, and use no office or shop printer. A USB printer does not work here: write by hand or take a stick.
- **A new Mac** needs `azlin_sign` and `azlin_verify`: `cargo build --release --locked -p azlin-crypto --features os-rng --example azlin_sign --example
  azlin_verify`, then `release_key_restore.sh --bin target/release/examples`.
- **What the Mac keeps:** nothing on its disk. The key is in memory, and for one signature on a RAM disk; macOS encrypts its swap.
- **Without the program:** every printed page says how the numbers are joined.

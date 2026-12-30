# Der Wurzelschlüssel der Updates

(English below.) Jede Azlin-App enthält nur einen Fingerabdruck: den des Wurzelschlüssels. Er signiert genau zwei Dinge: welcher Signierschlüssel gilt und
bis wann, und welcher Wurzelschlüssel als nächster kommt. Geht der Signierschlüssel verloren oder wird er gestohlen, bekommen alle installierten Apps mit dem
nächsten Update einen neuen, ohne neuen Download. Der Wurzelschlüssel liegt in keinem Computer: Es gibt nur seine drei Teile, zwei beliebige ergeben ihn.

## Einmal, vor der ersten Veröffentlichung (geschätzt 25 Minuten, wenn Sie alle Teile von Hand schreiben)

1. Drei Umschläge, beschriftet mit WURZEL 1, 2, 3 und dem Datum, Papier, Stift. Sie sind allein, kein geteilter Bildschirm, kein Foto.
2. Neues Fenster der App **Terminal**, im Ordner der Azlin-Quellen: `bash scripts/release_custody/release_root.sh new scripts/release_custody/root`
3. Jeden Teil abschreiben und einmal zurücktippen, wie beim Signierschlüssel (`KEY_CUSTODY.md`).
4. Fertig ist es, wenn **GOOD** dort steht. Die Umschläge kommen an drei Orte, **nie an einen, an dem ein Teil des Signierschlüssels liegt**.
5. Die Zeile, die das Programm am Ende zeigt (auch in `root/pin.txt`), kommt in `UPDATE_ROOT_KEYS` in `libs/appkit-config/src/anchors.rs`. Der Ordner `root` ist
   öffentlich und kommt mit in das Repository. Das macht, wer die Veröffentlichung baut.

Steht dort **NOT FINISHED**: alles aus diesem Lauf vernichten und neu anfangen. Der nächste Lauf macht einen anderen Schlüssel.

## Später

| Wann | Was |
|---|---|
| Jedes Jahr, zusammen mit der Prüfung der Teile | Zwei Teile holen: `release_root.sh name-key 1 NEUER_ORDNER --root root/root-1.hex`. Der Signierschlüssel gilt dann wieder 800 Tage. Ohne das nehmen die Apps nach Ablauf keine Updates mehr an. |
| Der Signierschlüssel ist gestohlen oder verloren | Einen neuen machen (`azlin_sign keygen`), dann `release_root.sh name-key 2 NEUER_ORDNER --root root/root-1.hex --key NEUER.hex`. Jede App, die das nächste Update gesehen hat, nimmt den alten nie wieder an. In derselben Änderung `UPDATE_KEY_FLOOR` auf 2 setzen. Die nächste Veröffentlichung enthält alle Apps und läuft mit `--before none`: Von einer Liste des alten Schlüssels wird nichts übernommen. Bekannte Lücken nennt dann `--safe-from azmail=0.3.1` (oder `=none`, `=not-yet`) für jede App. |
| Ein Teil der Wurzel ist weg, oder ein neuer Schlüssel soll es sein | `release_root.sh next 2 NEUER_ORDNER --root root/root-1.hex`. Der alte und der neue signieren den Schritt. Die neue Zeile kommt zu `UPDATE_ROOT_KEYS` dazu, die Dateien kommen in den Ordner `root`. |
| Zwei Teile der Wurzel sind weg | Wer beide hat, kann mit Zugang zum Server allen Apps einen eigenen Schlüssel geben. Sofort `next`, solange Sie selbst noch zwei Teile haben, und in `UPDATE_ROOT_KEYS` die alte Zeile durch die neue **ersetzen**. Sonst hilft nur ein neuer Download für alle. |

---

# The root key of the updates

Every Azlin app holds one fingerprint: the one of the root key. The root key signs two things only: which signing key counts and until when, and which root key
comes next. When the signing key is lost or stolen, every installed app gets a new one with its next update, without a new download. The root key is in no
computer: its three parts are all there is, and any two give it back.

## Once, before the first public release (estimated: 25 minutes when all parts are written by hand)

1. Three envelopes, marked ROOT 1, 2, 3 and with the date, paper, a pen. Be alone, no shared screen, no photo.
2. A new window of the app **Terminal**, in the folder of the Azlin sources: `bash scripts/release_custody/release_root.sh new scripts/release_custody/root`
3. Write down every part and type it back once, as for the signing key (`KEY_CUSTODY.md`).
4. You are done when it says **GOOD**. The envelopes go to three places, **never one where a part of the signing key lies**.
5. The line that the program shows at the end (also in `root/pin.txt`) goes into `UPDATE_ROOT_KEYS` in `libs/appkit-config/src/anchors.rs`. The folder `root` is
   public and goes into the repository. Whoever builds the release does that.

If it says **NOT FINISHED**: destroy everything of this run and start again. The next run makes another key.

## Later

| When | What |
|---|---|
| Every year, with the check of the parts | Take two parts: `release_root.sh name-key 1 NEW_FOLDER --root root/root-1.hex`. The signing key then counts for 800 days again. Without it the apps take no more updates when it has run out. |
| The signing key is stolen or lost | Make a new one (`azlin_sign keygen`), then `release_root.sh name-key 2 NEW_FOLDER --root root/root-1.hex --key NEW.hex`. Every app that has seen the next update never takes the old one again. Set `UPDATE_KEY_FLOOR` to 2 in the same change. The next release holds every app and runs with `--before none`: nothing is taken over from a list of the old key. Known holes are then named with `--safe-from azmail=0.3.1` (or `=none`, `=not-yet`) for every app. |
| One part of the root is gone, or a new key is wanted | `release_root.sh next 2 NEW_FOLDER --root root/root-1.hex`. The old and the new one sign the step. The new line is added to `UPDATE_ROOT_KEYS`, the files go into the folder `root`. |
| Two parts of the root are gone | Whoever has both, and access to the server, can give all apps a key of his own. Do `next` at once while you still have two parts yourself, and **replace** the old line in `UPDATE_ROOT_KEYS` by the new one. Else only a new download helps everybody. |

## A release

`scripts/sign-release.sh apps --dir RELEASE_FOLDER --version 0.3.0 --signer tools/release_sign.sh --out stable.json` shows every app with its version and its
systems, asks for the version, signs once for all of them and checks the result with the code of the apps. The file goes to
`https://azlin.io/dl/updates/stable.json` and into the GitHub release `app-updates`; with the first one the row
`{"app": "updates", "repo": "fschutt/azul", "tag": "app-updates", "files": "*.json"}` goes into `doc/workers/downloads/sources.json`.

- What was signed last stays as `root/signed-stable.json` in the repository, and the next list is made from it: an app that is not in the release folder keeps its place. Never
  use a downloaded list for that: what is taken over is signed again.
- Never take the newest version of an app out of the list: apps refuse to go back. A bad release is halted (the same call with `--rollout halted`) or replaced by a higher version. Halted: nobody is offered it, new people get the version before it. That holds for AzWorkspace and the apps. The download page, Homebrew, winget and the other package managers know nothing of the list: put the version before it back there by hand.
- The release closes a security hole: `--closes-hole azmail,azdrive`, or `all`. These apps go to everyone at once, and whoever has an older version is told that
  it has a hole, also after later releases.
- The signing reads the lists of all channels online, for the known holes only: what stable names is known in the next beta list, and the other way round. Without them nothing
  is signed. After a release that closes a hole, sign the list of the other channel again too.
- A list counts for 400 days. Sign it again before, also without a new release.
- `RELEASE_FLOORS` (anchors.rs) is raised when a release is retired because of a hole: a first install then takes nothing older.

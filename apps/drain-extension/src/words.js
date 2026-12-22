// Azlin Drain, the reasons a run gives: on its panel, on the extension's page, in the files it writes. In the language of the browser.
(function (root) {
  "use strict";
  const WHY = {
    en: {
      anchor: "the page looks different from what this step expects", target: "the page looks different from what this step expects", expect: "the page did not go on after this step",
      changed: "the list changed while it was read", closed: "the item did not open", other: "the page shows another item than the list", stale: "the page still showed the text of the item before",
      drawing: "the page did not finish drawing the item", locked: "locked", slowFile: "could not be loaded from the site", answered: "the site answered {n}", large: "larger than 40 MB",
      pause: "the site asks for a longer pause ({n} s)", notSaved: "not saved", site: "on another site", many: "more than {n} files in one item", empty: "empty", noAddress: "the page has no address for it",
      noLink: "no download link", invalid: "not a valid .{n}", patience: "paused for too long", panel: "the page removed the panel with Stop", again: "the recorded list finds more buttons than items: record it again",
      noList: "the list was not found on the page", hidden: "waiting: the run goes on when its tab is in front",
      refused: "not opened: {n}", button: "it is a button", beside: "it stands beside another one", everywhere: "the same stands in every row", inside: "it is a part of another row", nameless: "it has no text", called: "it is called \u201c{n}\u201d", noId: "it has no id",
      unreached: "{n} items of the list were not seen again: go on, or start anew", noText: "{n} without a text", unchecked: "{n} could not be compared with the list", partial: "{n} show text outside the recorded area",
      moving: "{n} were still changing when they were read", same: "{n} with a text that another one showed too", alike: "{n} rows have the same words as another one",
      film: "a film", sound: "a sound", embedded: "an embedded file", page: "an embedded page", drawing2: "a drawing",
    },
    de: {
      anchor: "die Seite sieht bei diesem Schritt anders aus als erwartet", target: "die Seite sieht bei diesem Schritt anders aus als erwartet", expect: "die Seite ging nach diesem Schritt nicht weiter",
      changed: "die Liste hat sich beim Lesen ge\u00e4ndert", closed: "das Element \u00f6ffnete sich nicht", other: "die Seite zeigt ein anderes Element als die Liste", stale: "die Seite zeigte noch den Text des Elements davor",
      drawing: "die Seite wurde mit dem Element nicht fertig", locked: "gesperrt", slowFile: "konnte nicht von der Website geladen werden", answered: "die Website antwortete mit {n}", large: "gr\u00f6\u00dfer als 40 MB",
      pause: "die Website bittet um eine l\u00e4ngere Pause ({n} s)", notSaved: "nicht gespeichert", site: "liegt auf einer anderen Website", many: "mehr als {n} Dateien in einem Element", empty: "leer", noAddress: "die Seite hat keine Adresse daf\u00fcr",
      noLink: "kein Link zum Herunterladen", invalid: "keine g\u00fcltige .{n}", patience: "zu lange angehalten", panel: "die Seite hat das Feld mit Stoppen entfernt", again: "die aufgenommene Liste findet mehr Schaltfl\u00e4chen als Elemente: neu aufnehmen",
      noList: "die Liste wurde auf der Seite nicht gefunden", hidden: "wartet: der Lauf geht weiter, wenn sein Tab vorne ist",
      refused: "nicht ge\u00f6ffnet: {n}", button: "es ist eine Schaltfl\u00e4che", beside: "es steht neben einem anderen", everywhere: "dasselbe steht in jeder Zeile", inside: "es ist ein Teil einer anderen Zeile", nameless: "es hat keinen Text", called: "es hei\u00dft \u201e{n}\u201c", noId: "es hat keine Kennung",
      unreached: "{n} Elemente der Liste wurden nicht wieder gefunden: weitermachen oder neu beginnen", noText: "{n} ohne Text", unchecked: "{n} lie\u00dfen sich nicht mit der Liste vergleichen", partial: "{n} zeigen Text au\u00dferhalb des aufgenommenen Bereichs",
      moving: "{n} \u00e4nderten sich noch beim Lesen", same: "{n} mit einem Text, den auch ein anderes zeigte", alike: "{n} Zeilen haben dieselben W\u00f6rter wie eine andere",
      film: "ein Film", sound: "eine Tonaufnahme", embedded: "eine eingebettete Datei", page: "eine eingebettete Seite", drawing2: "eine Zeichnung",
    },
  };
  const say = (lang) => (code, n = "") => ((WHY[lang] || WHY.en)[code] ?? WHY.en[code] ?? code).replace("{n}", () => String(n));
  root.DrainWords = { WHY, say, lang: () => ((root.navigator?.language || "en").startsWith("de") ? "de" : "en") };
})(typeof globalThis !== "undefined" ? globalThis : this);

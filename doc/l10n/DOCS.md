# Long documents in other languages

The short texts of the site (headings, buttons, labels, the sentences of a page) are keys in `doc/l10n/en/*.ftl`. A long
document has no keys. Its English file is the source, and a translation is a file of its own next to it. A document with no
translation is shown in English, never empty and never an error.

## Where a translation lives

- The guide: `doc/guide/en/<path>.md` has the translation `doc/guide/de/<path>.md`. The folder `en` is replaced by the code.
- Any other document: `doc/ci_docs/docs.md` has the translation `doc/ci_docs/docs.de.md`. The code goes before `.md`.
- The docs and the changelog of an app are written in `api.json`, and that stays so. Their English names for this purpose are
  `doc/app_docs/<slug>/docs.md` and `doc/app_docs/<slug>/changelog.md`, and the translations are `docs.de.md` and
  `changelog.de.md` in the same folder.
- The reference of the API: the labels of its pages are keys, the prose of `api.json` stays English. A translation of the
  description of a class would be `doc/api_docs/<Class>.de.md`, found by the same rule.
- The blog has no translation.

`azul-doc l10n docs` lists the documents of each group and how many have a translation in each released language.

## The documents that are translated today

A page of `doc/docs_pages/<family>/<slug>.md` with a file `<slug>.de.md` next to it is written twice: at its address and at
`/de/<address>` (`doc/src/docgen/docs_pages.rs`). The two name each other in the head (`hreflang`) and in the last line of the footer
("de / [en]"). The menu and the footer of the German page are German, from the same keys (`doc/src/l10n/pass.rs`). A link with
`data-lang-href="de"` leads a reader of German to the German page: the footer has it on Support, Privacy and Imprint. A test holds that
these three exist in every released language.

## Design: how a reader will switch

This part is the design for the guide and the documentation of the products, and the build does not write those pages yet (see "What
the code does today" below). A translated document will be its own page at `/de/<address of the English page>`, written at build time from the translated file and only
when the file exists. The English page will name it as the alternative for German (`<link rel="alternate" hreflang="de">`),
and the language line in the footer will open it when the reader picks `de`. The translated page will have `lang="de"`, its menu
and its buttons will come from the dictionaries as on every page, and its text will be the document. The code `en` on it will
open the English address. A document will be read without JavaScript, and the script will only keep the choice of the reader.

## A document with no translation

A page that has no translation keeps the footer line as it is: the language is chosen for the menu and the buttons, and the
document under them stays English. Such a document sits in an element marked `data-i18n-en`, so the build does not count it as
a text without a key. The pass marks these elements itself (`mark_islands` in `doc/src/l10n/docs.rs`), by class: the column of
a guide chapter and its title, the documents and the readme of an app, the notes of a release, the pages of a product's
documents, the text of the API reference and the summary and the lists of the API on the widgets page. To add a kind of
document to the list, add its class there. A name or a command that a generator writes (a class of the API, a file name) is
marked `data-i18n-code`.

## Pages that are prepared

`doc/l10n/offered.toml` has two kinds of entries. A page in `pages` is translated: each of its keys has a text in every
released language, and the build refuses a page that lacks one. A page in `below` (an address and everything under it) or in
`prepared` (one page) is prepared: every text of it is a key, so a new language can be added by writing the files in
`doc/l10n/<code>/`, and until a key has its text the page shows the English of it. `azul-doc l10n check` says how many keys a language
lacks on the prepared pages.

## What the code does today

`doc/src/l10n/docs.rs` holds the lookup: from the path of an English document and a language it gives the path of the
translation and says whether the file exists, and it reads the translation or, when there is none, the English text and the
word `en` for the language that was used. The tests hold it: a missing file, an empty file and a language that is no
language all give the English text. The pages for the translated documents (`/de/...`) are not written yet, because no
document is translated; the lookup is the one place that the writers of the guide, of the product docs and of the app docs
call when they are.

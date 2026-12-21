# AzPdf's words in English (src/l10n.rs). Every key the source names is here and in de.ftl.

## The window

azpdf-about-summary = PDF viewer with page thumbnails, outline navigation, zoom, search, and signatures.
azpdf-opening-empty = Opening…
azpdf-could-not-open = The PDF could not be opened
azpdf-no-document = No document open
azpdf-no-document-detail = Open a PDF, drop one on this window, or pick a recent document.
azpdf-open-pdf-action = Open PDF…
azpdf-recent = Recent
azpdf-recent-page = p. { $page } of { $count }

## The toolbar

azpdf-document = Document
azpdf-open = Open
azpdf-previous-page = Previous page
azpdf-next-page = Next page
azpdf-first-page-now = This is the first page
azpdf-last-page-now = This is the last page
azpdf-page = Page
azpdf-page-count-name = Page count
azpdf-zoom = Zoom
azpdf-zoom-in = Zoom in
azpdf-zoom-out = Zoom out
azpdf-fit-width = Fit width
azpdf-fit-page = Fit page
azpdf-find = Find in document
azpdf-settings = Settings
azpdf-export-filled = Export filled PDF
azpdf-save-signed = Save signed PDF
azpdf-sign = Sign
azpdf-sign-title = Signature
azpdf-sign-pad = Signature pad
azpdf-sign-hint = Draw the signature with the mouse, a pen or a finger.
azpdf-sign-saved-shown = Your saved signature. Draw on the pad for a new one.
azpdf-sign-here = Sign here
azpdf-sign-clear = Clear
azpdf-sign-cancel = Cancel
azpdf-sign-use = Use signature
azpdf-sign-nothing-drawn = Draw your signature first.
azpdf-sign-click-page = Click on a page where the signature goes.
azpdf-sign-placed = Signature placed on page { $page }.
azpdf-sign-placed-name = Signature
azpdf-sign-remove = Remove signature
azpdf-sign-not-kept = The signature could not be kept for next time (keyring).

## The pages, the outline, the search

azpdf-pages = Pages
azpdf-outline = Outline
azpdf-thumbnails = Page thumbnails
azpdf-no-outline = This document has no outline.
azpdf-page-n = Page { $page }
azpdf-searching = Searching…
azpdf-no-matches = No matches
azpdf-matches =
    { $count ->
        [one] 1 match
       *[other] { $count } matches
    }
azpdf-no-matches-for = No matches for “{ $query }”
azpdf-close-search = Close the search
azpdf-and-more = … and { $count } more
azpdf-landscape = landscape

## Shortcuts

azpdf-open-pdf = Open a PDF
azpdf-shortcuts-view = View
azpdf-shortcuts-search = Search
azpdf-shortcut-actual-size = Actual size (100 %)
azpdf-shortcut-next-previous = The next / previous page
azpdf-shortcut-first-last = The first / last page
azpdf-shortcut-find = Find in the document

## Notices

azpdf-making-sample = Making the sample document…
azpdf-opening = Opening { $title }…
azpdf-page-count =
    { $count ->
        [one] 1 page
       *[other] { $count } pages
    }
azpdf-pages-skipped =
    { $count ->
        [one] 1 page — { $skipped } parts of the file were skipped
       *[other] { $count } pages — { $skipped } parts of the file were skipped
    }
azpdf-open-file-failed = { $title } could not be read: { $why }
azpdf-open-no-pdf = { $title } is not a PDF.
azpdf-open-protected = { $title } is protected by a password. AzPdf opens files without a password.
azpdf-open-damaged = { $title } is damaged: { $why }
azpdf-shortcut-next-hit = The next match
azpdf-shortcut-previous-hit = The previous match
azpdf-shortcut-save-copy = Save the filled or signed copy
azpdf-saved = Saved { $name }
azpdf-not-filled = The form could not be filled: { $why }
azpdf-sample-not-made = Could not create sample PDF: { $why }
azpdf-recent-not-saved = The recent list could not be saved: { $why }
azpdf-sample-not-saved = The sample could not be saved: { $why }
azpdf-pdf-documents = PDF documents
azpdf-gone = { $title } is no longer available
azpdf-reading-text = Reading the pages’ text…
azpdf-filling-form = Filling in the form…

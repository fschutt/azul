---
slug: architecture/limits
title: Input Limits
language: en
canonical_slug: architecture/limits
audience: external
maturity: wip
guide_order: 45
topic_only: false
short_desc: What one input can ask of the engine, where it is capped, and how to lift the cap
prerequisites: [architecture/components]
default-search-keys:
  - App
---

# Input Limits

An input that is hostile or only silly must not stall or kill the app: a clipboard of a gigabyte, a box a trillion pixels tall, a commit of a book into a one-line field. The engine caps such an input at a size an app can live with, says so once with a diagnostic on stderr, and goes on. It never panics for it and never drops the rest silently. A cap is a default, not a wall: a library job that really needs the whole input lifts it, in the settings or with the variable of the row.

## The limits

| Input | Default | Lift or change it | The diagnostic |
| --- | --- | --- | --- |
| Text that one paste, or one read of the system clipboard, takes | 16 MiB | `AZ_MAX_CLIPBOARD_TEXT` (bytes, or a number with `k`, `m`, `g`; `0` or `unlimited` takes it all) | `[azul][clipboard] the clipboard offered N bytes of text; the first M are taken` |
| Text that one commit of a text field takes: typed, a composing step's commit, a paste | 16 MiB | `AZ_MAX_TEXT_INPUT` (the same forms), or `WindowSettings::max_text_input` | `[azul][text-input] a commit of N bytes of text is cut to the first M`, or the clipboard line when it was a paste |
| One flavour (text, HTML, an image) that a platform's clipboard transport reads | 64 MiB | fixed: the transport falls back to a smaller flavour of the same clipboard | (none: the larger flavour is not read) |
| Pages that a paged layout produces | 10,000 | `FakePageConfig::with_max_pages` (`0` is no limit) | `PagedLayoutResult::truncated` |

A number under 1 KiB for a text limit is 1 KiB: a limit that cuts a sentence is a mistake, not a limit.

## How a text is cut

The cut is at a character boundary, never inside a character. A clipboard that offers plain text, styled runs and an HTML flavour keeps the plain text up to the limit and drops the styled runs and the HTML of a cut text, since both describe the whole text; files, an image and a link of the same clipboard are not text and stay. A paste that is too long is pasted cut: the field holds the first part of it and keeps working.

## Where the settings live

The variables are read once when the app starts (`AppSettings::from_lookup`), like every other setting of the engine, and travel in the settings structs: `ShellSettings::max_clipboard_text` for the shells' clipboard reads, `WindowSettings::max_text_input` for the text fields of a layout window. A library that builds a `LayoutWindow` itself sets the field before the first layout.
